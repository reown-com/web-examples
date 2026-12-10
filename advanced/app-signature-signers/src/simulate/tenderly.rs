//! Simulation with Tenderly's simulate-bundle API:
//! `POST https://api.tenderly.co/api/v1/account/{account}/project/{project}/simulate-bundle`
//! with header `X-Access-Key` (https://docs.tenderly.co/reference/api#tag/Simulations).
//!
//! Each simulation is `simulation_type: "full"` with `save: false`, so nothing is stored. The
//! call trace (`transaction.transaction_info.call_trace`) is converted into a [`Frame`] tree
//! and extracted like an anvil trace, so both backends apply the same rules. Tenderly's own
//! `asset_changes` aren't trusted on their own: they're a convenience view of the same logs.
//!
//! Configuration: `TENDERLY_ACCOUNT`, `TENDERLY_PROJECT`, `TENDERLY_ACCESS_KEY`.

use {
    super::{Frame, FrameLog, SimulationResult, Simulator, extract::extract},
    crate::{chains, request::Call},
    alloy::primitives::{Address, B256, Bytes, U256},
    async_trait::async_trait,
    serde::Deserialize,
    serde_json::{Value, json},
    std::str::FromStr,
};

pub struct TenderlySimulator {
    client: reqwest::Client,
    url: String,
    access_key: String,
}

impl TenderlySimulator {
    pub fn new(account: &str, project: &str, access_key: String) -> Self {
        Self {
            client: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(20))
                .build()
                .expect("reqwest client"),
            url: format!(
                "https://api.tenderly.co/api/v1/account/{account}/project/{project}/simulate-bundle"
            ),
            access_key,
        }
    }

    pub fn from_env() -> anyhow::Result<Self> {
        let var = |k: &str| std::env::var(k).map_err(|_| anyhow::anyhow!("{k} is not set"));
        Ok(Self::new(
            &var("TENDERLY_ACCOUNT")?,
            &var("TENDERLY_PROJECT")?,
            var("TENDERLY_ACCESS_KEY")?,
        ))
    }
}

#[async_trait]
impl Simulator for TenderlySimulator {
    async fn simulate(
        &self,
        chain_id: u64,
        from: Address,
        calls: &[Call],
    ) -> anyhow::Result<SimulationResult> {
        let simulations: Vec<Value> = calls
            .iter()
            .map(|c| {
                json!({
                    "network_id": chain_id.to_string(),
                    "from": from,
                    "to": c.to,
                    "input": c.data,
                    "value": c.value.to_string(),
                    "gas_price": "0",
                    "save": false,
                    "save_if_fails": false,
                    "simulation_type": "full",
                })
            })
            .collect();
        let response: Value = self
            .client
            .post(&self.url)
            .header("X-Access-Key", &self.access_key)
            .json(&json!({ "simulations": simulations }))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        parse_bundle(&response, chains::wrapped_native(chain_id))
    }
}

/// Converts a simulate-bundle response into a [`SimulationResult`].
pub fn parse_bundle(
    response: &Value,
    wrapped_native: Option<Address>,
) -> anyhow::Result<SimulationResult> {
    let results = response["simulation_results"]
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("no simulation_results in Tenderly's response"))?;
    let mut frames = Vec::new();
    let mut failure = None;
    for (i, r) in results.iter().enumerate() {
        let tx = &r["transaction"];
        let info = &tx["transaction_info"];
        if tx["status"].as_bool() == Some(false) {
            failure = Some(format!(
                "call {i} reverted: {}",
                tx["error_message"].as_str().unwrap_or("unknown")
            ));
            break;
        }
        let mut frame = frame_of(&info["call_trace"])
            .ok_or_else(|| anyhow::anyhow!("call {i}: no call_trace"))?;
        // Tenderly lists every log of the transaction at the top level; attach them to the root
        // frame only when the trace carries none, so nothing is counted twice.
        if !has_logs(&frame) {
            frame.logs = info["logs"]
                .as_array()
                .map(|logs| logs.iter().filter_map(|l| log_of(&l["raw"])).collect())
                .unwrap_or_default();
        }
        frames.push(frame);
    }
    let mut result = extract(&frames, wrapped_native);
    result.success = failure.is_none();
    result.revert_reason = failure;
    Ok(result)
}

fn has_logs(f: &Frame) -> bool {
    !f.logs.is_empty() || f.calls.iter().any(has_logs)
}

#[derive(Deserialize)]
struct RawLog {
    address: String,
    #[serde(default)]
    topics: Vec<String>,
    #[serde(default)]
    data: String,
}

fn log_of(raw: &Value) -> Option<FrameLog> {
    let raw: RawLog = serde_json::from_value(raw.clone()).ok()?;
    Some(FrameLog {
        address: Address::from_str(&raw.address).ok()?,
        topics: raw
            .topics
            .iter()
            .map(|t| B256::from_str(t).ok())
            .collect::<Option<_>>()?,
        data: Bytes::from_str(if raw.data.is_empty() { "0x" } else { &raw.data }).ok()?,
    })
}

fn frame_of(v: &Value) -> Option<Frame> {
    if v.is_null() {
        return None;
    }
    let addr = |k: &str| v[k].as_str().and_then(|s| Address::from_str(s).ok());
    let value = match &v["value"] {
        Value::String(s) if s.starts_with("0x") => U256::from_str_radix(&s[2..], 16).ok(),
        Value::String(s) => U256::from_str_radix(s, 10).ok(),
        Value::Number(n) => n.as_u64().map(U256::from),
        _ => None,
    };
    let error = v["error"]
        .as_str()
        .filter(|e| !e.is_empty())
        .map(str::to_owned);
    Some(Frame {
        kind: v["call_type"].as_str().unwrap_or("CALL").to_owned(),
        from: addr("from")?,
        to: addr("to"),
        value,
        input: v["input"]
            .as_str()
            .and_then(|s| Bytes::from_str(s).ok())
            .unwrap_or_default(),
        revert_reason: error.clone(),
        error,
        logs: v["logs"]
            .as_array()
            .map(|logs| {
                logs.iter()
                    .filter_map(|l| log_of(l.get("raw").unwrap_or(l)))
                    .collect()
            })
            .unwrap_or_default(),
        calls: v["calls"]
            .as_array()
            .map(|c| c.iter().filter_map(frame_of).collect())
            .unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use {super::*, crate::simulate::Asset, alloy::primitives::I256};

    /// A trimmed response in the shape of Tenderly's simulate-bundle API (synthetic values).
    #[test]
    fn parses_a_bundle_with_top_level_logs() {
        let transfer = "0xddf252ad1be2c89b69c2b068fc378daa952ba7f163c4a11628f55a4df523b3ef";
        let user = "0x1111111111111111111111111111111111111111";
        let pool = "0x2222222222222222222222222222222222222222";
        let token = "0x3333333333333333333333333333333333333333";
        let pad = |a: &str| format!("0x000000000000000000000000{}", &a[2..]);
        let response = json!({
            "simulation_results": [{
                "transaction": {
                    "status": true,
                    "transaction_info": {
                        "call_trace": { "call_type": "CALL", "from": user, "to": pool, "value": "0x5", "input": "0x12345678", "calls": [] },
                        "logs": [{ "raw": { "address": token, "topics": [transfer, pad(user), pad(pool)], "data": format!("0x{:064x}", 42) } }]
                    }
                }
            }]
        });
        let r = parse_bundle(&response, None).unwrap();
        assert!(r.success);
        let user = Address::from_str(user).unwrap();
        assert_eq!(r.delta(user, Asset::Native), I256::try_from(-5).unwrap());
        assert_eq!(
            r.delta(
                user,
                Asset::Erc20 {
                    token: Address::from_str(token).unwrap()
                }
            ),
            I256::try_from(-42).unwrap()
        );
    }

    #[test]
    fn a_failed_simulation_is_a_revert() {
        let response = json!({ "simulation_results": [{ "transaction": { "status": false, "error_message": "STF" } }] });
        let r = parse_bundle(&response, None).unwrap();
        assert!(!r.success);
        assert!(r.revert_reason.unwrap().contains("STF"));
    }
}
