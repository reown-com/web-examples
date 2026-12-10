//! Parsing `requestJson`: the plaintext JSON-RPC message the WalletConnect SDK is about to send,
//! exactly the text `sub` hashes. The policy reads this parsed text and nothing else, so what it
//! approves is what the wallet shows.
//!
//! Message shapes (Sign v2 and Sign v3 share them):
//! - connections: `wc_sessionPropose` (v2), `wc_sessionCreate` (v3), `wc_sessionAuthenticate`;
//! - session housekeeping the app sends: `wc_sessionPing`, `wc_sessionDelete`, `wc_sessionExtend`,
//!   `wc_sessionUpdate`, `wc_sessionEvent`;
//! - JSON-RPC responses (Sign v3 signs every message, its acks included);
//! - `wc_sessionRequest`: `{ params: { chainId: "eip155:<n>", request: { method, params } } }`,
//!   which is what reaches the user's wallet as a prompt.

use {
    alloy::{
        dyn_abi::TypedData,
        primitives::{Address, Bytes, U256},
    },
    serde_json::Value,
    std::str::FromStr,
};

/// A refusal reason for malformed input. Carried to the frontend as `400`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct Malformed(pub String);

fn bad(msg: impl Into<String>) -> Malformed {
    Malformed(msg.into())
}

#[derive(Debug, Clone)]
pub enum WcMessage {
    /// A connection request: `method` is `wc_sessionPropose`, `wc_sessionCreate` or
    /// `wc_sessionAuthenticate`.
    Connect { method: String, params: Value },
    /// Session housekeeping that can't move value.
    Housekeeping { method: String },
    /// A JSON-RPC response (`result` or `error`, no `method`).
    Response,
    /// A request the wallet shows to the user.
    SessionRequest(Request),
}

/// Housekeeping messages an app may send on a session.
pub const HOUSEKEEPING_METHODS: &[&str] = &[
    "wc_sessionPing",
    "wc_sessionDelete",
    "wc_sessionExtend",
    "wc_sessionUpdate",
    "wc_sessionEvent",
];

pub const CONNECT_METHODS: &[&str] = &[
    "wc_sessionPropose",
    "wc_sessionCreate",
    "wc_sessionAuthenticate",
];

/// A wallet request, normalized.
#[derive(Debug, Clone)]
pub struct Request {
    /// The EVM chain id from `params.chainId` (`eip155:<n>`).
    pub chain_id: u64,
    /// The wallet method, e.g. `eth_sendTransaction`.
    pub method: String,
    /// The account that signs: `from`, or the typed data / personal_sign account.
    pub account: Address,
    pub action: Action,
    /// Unix seconds when the request is evaluated. Policies use this, never the system clock, so
    /// fork tests can evaluate a historical transaction at its own block time.
    pub now: u64,
}

#[derive(Debug, Clone)]
pub enum Action {
    /// `eth_sendTransaction` / `eth_signTransaction` (one call) or `wallet_sendCalls` (a batch,
    /// simulated in order).
    Transactions { calls: Vec<Call> },
    /// `eth_signTypedData_v4` (and `_v3`): EIP-712 typed data, parsed and hashable.
    TypedData(Box<TypedDataRequest>),
    /// `personal_sign`: an EIP-191 message.
    PersonalSign { message: Bytes },
    /// A request that asks the wallet for nothing it signs: chain switches, capability and call
    /// status queries. `chain` is the chain a switch targets, if any.
    Informational { chain: Option<u64> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    pub to: Address,
    pub data: Bytes,
    pub value: U256,
}

impl Call {
    pub fn selector(&self) -> Option<[u8; 4]> {
        self.data.get(..4).map(|s| s.try_into().expect("4 bytes"))
    }
}

#[derive(Debug, Clone)]
pub struct TypedDataRequest {
    pub typed: TypedData,
    /// The typed data as JSON, for policies that read the message by field name.
    pub raw: Value,
}

impl TypedDataRequest {
    pub fn primary_type(&self) -> &str {
        &self.typed.primary_type
    }

    pub fn message(&self) -> &Value {
        &self.raw["message"]
    }

    pub fn domain_chain_id(&self) -> Option<u64> {
        self.typed.domain.chain_id.map(|c| c.to::<u64>())
    }

    pub fn verifying_contract(&self) -> Option<Address> {
        self.typed.domain.verifying_contract
    }
}

/// Parses `requestJson`. `now` is stamped on wallet requests.
pub fn parse(request_json: &str, now: u64) -> Result<WcMessage, Malformed> {
    let rpc: Value = serde_json::from_str(request_json)
        .map_err(|e| bad(format!("requestJson isn't JSON: {e}")))?;
    let Some(obj) = rpc.as_object() else {
        return Err(bad("requestJson isn't a JSON-RPC object"));
    };
    let Some(method) = obj.get("method").and_then(Value::as_str) else {
        if obj.contains_key("id") && (obj.contains_key("result") || obj.contains_key("error")) {
            return Ok(WcMessage::Response);
        }
        return Err(bad("not a JSON-RPC request or response"));
    };
    let params = obj.get("params").cloned().unwrap_or(Value::Null);
    if CONNECT_METHODS.contains(&method) {
        return Ok(WcMessage::Connect {
            method: method.to_owned(),
            params,
        });
    }
    if HOUSEKEEPING_METHODS.contains(&method) {
        return Ok(WcMessage::Housekeeping {
            method: method.to_owned(),
        });
    }
    if method != "wc_sessionRequest" {
        return Err(bad(format!("{method} isn't a message an app sends")));
    }
    let chain_id = parse_caip2(
        params["chainId"]
            .as_str()
            .ok_or_else(|| bad("no chainId"))?,
    )?;
    let inner = &params["request"];
    let wallet_method = inner["method"]
        .as_str()
        .ok_or_else(|| bad("no request.method"))?
        .to_owned();
    let wallet_params = &inner["params"];
    let (account, action) = parse_wallet_request(&wallet_method, wallet_params, chain_id)?;
    Ok(WcMessage::SessionRequest(Request {
        chain_id,
        method: wallet_method,
        account,
        action,
        now,
    }))
}

/// `eip155:<n>` to `n`. Other namespaces are refused: these examples cover EVM apps.
pub fn parse_caip2(chain: &str) -> Result<u64, Malformed> {
    let reference = chain
        .strip_prefix("eip155:")
        .ok_or_else(|| bad(format!("{chain} isn't an EVM chain")))?;
    reference
        .parse::<u64>()
        .map_err(|_| bad(format!("{chain} isn't a valid eip155 chain id")))
}

fn parse_wallet_request(
    method: &str,
    params: &Value,
    chain_id: u64,
) -> Result<(Address, Action), Malformed> {
    match method {
        "eth_sendTransaction" | "eth_signTransaction" => {
            let tx = params
                .get(0)
                .ok_or_else(|| bad(format!("{method} without a transaction")))?;
            let (from, call) = parse_tx(tx, chain_id)?;
            Ok((from, Action::Transactions { calls: vec![call] }))
        }
        "wallet_sendCalls" => {
            let p = params
                .get(0)
                .ok_or_else(|| bad("wallet_sendCalls without params"))?;
            if let Some(c) = p.get("chainId") {
                let c = parse_u256(c).map_err(|_| bad("wallet_sendCalls chainId"))?;
                if c != U256::from(chain_id) {
                    return Err(bad(
                        "wallet_sendCalls chainId differs from the session request's",
                    ));
                }
            }
            let from = parse_address(p.get("from").ok_or_else(|| {
                bad("wallet_sendCalls without from: the signer can't tell whose calls these are")
            })?)?;
            let calls = p["calls"]
                .as_array()
                .ok_or_else(|| bad("wallet_sendCalls without calls"))?;
            if calls.is_empty() || calls.len() > 16 {
                return Err(bad("wallet_sendCalls needs 1 to 16 calls"));
            }
            let calls = calls
                .iter()
                .map(|c| parse_call(c, chain_id))
                .collect::<Result<Vec<_>, _>>()?;
            Ok((from, Action::Transactions { calls }))
        }
        "eth_signTypedData_v4" | "eth_signTypedData_v3" | "eth_signTypedData" => {
            let account = parse_address(
                params
                    .get(0)
                    .ok_or_else(|| bad("typed data without account"))?,
            )?;
            let raw = params
                .get(1)
                .ok_or_else(|| bad("typed data without data"))?;
            let raw: Value = match raw {
                Value::String(s) => serde_json::from_str(s)
                    .map_err(|e| bad(format!("typed data isn't JSON: {e}")))?,
                v => v.clone(),
            };
            let typed: TypedData = serde_json::from_value(raw.clone())
                .map_err(|e| bad(format!("invalid typed data: {e}")))?;
            // The wallet hashes exactly this; refuse what it couldn't.
            typed
                .eip712_signing_hash()
                .map_err(|e| bad(format!("typed data doesn't hash: {e}")))?;
            Ok((
                account,
                Action::TypedData(Box::new(TypedDataRequest { typed, raw })),
            ))
        }
        "personal_sign" => {
            let message = params
                .get(0)
                .and_then(Value::as_str)
                .ok_or_else(|| bad("personal_sign without message"))?;
            let account = parse_address(
                params
                    .get(1)
                    .ok_or_else(|| bad("personal_sign without account"))?,
            )?;
            let message = if let Some(hex) = message.strip_prefix("0x") {
                Bytes::from(
                    alloy::hex::decode(hex).map_err(|_| bad("personal_sign message isn't hex"))?,
                )
            } else {
                Bytes::from(message.as_bytes().to_vec())
            };
            Ok((account, Action::PersonalSign { message }))
        }
        "wallet_switchEthereumChain" | "wallet_addEthereumChain" => {
            let target = params
                .get(0)
                .and_then(|p| p.get("chainId"))
                .ok_or_else(|| bad(format!("{method} without chainId")))?;
            let target = parse_u256(target).map_err(|_| bad("chainId"))?.to::<u64>();
            Ok((
                Address::ZERO,
                Action::Informational {
                    chain: Some(target),
                },
            ))
        }
        "wallet_getCapabilities"
        | "wallet_getCallsStatus"
        | "wallet_showCallsStatus"
        | "eth_accounts"
        | "eth_requestAccounts"
        | "eth_chainId" => Ok((Address::ZERO, Action::Informational { chain: None })),
        other => Err(bad(format!(
            "{other} isn't supported: refused rather than signed blind"
        ))),
    }
}

fn parse_tx(tx: &Value, chain_id: u64) -> Result<(Address, Call), Malformed> {
    let from = parse_address(
        tx.get("from")
            .ok_or_else(|| bad("transaction without from"))?,
    )?;
    if let Some(c) = tx.get("chainId")
        && parse_u256(c).map_err(|_| bad("chainId"))? != U256::from(chain_id)
    {
        return Err(bad(
            "transaction chainId differs from the session request's",
        ));
    }
    Ok((from, parse_call(tx, chain_id)?))
}

fn parse_call(c: &Value, _chain_id: u64) -> Result<Call, Malformed> {
    // EIP-7702 delegations hand the account's code to another contract: never part of an app flow.
    if c.get("authorizationList").is_some_and(|a| !a.is_null()) {
        return Err(bad("EIP-7702 authorizations are refused"));
    }
    let to = c
        .get("to")
        .filter(|t| !t.is_null())
        .ok_or_else(|| bad("contract creation is refused: the call needs a to address"))?;
    let to = parse_address(to)?;
    let data = match c.get("data").or_else(|| c.get("input")) {
        None | Some(Value::Null) => Bytes::new(),
        Some(Value::String(s)) => {
            let hex = s
                .strip_prefix("0x")
                .ok_or_else(|| bad("data must be 0x-prefixed hex"))?;
            Bytes::from(alloy::hex::decode(hex).map_err(|_| bad("data isn't hex"))?)
        }
        Some(_) => return Err(bad("data must be a hex string")),
    };
    let value = match c.get("value") {
        None | Some(Value::Null) => U256::ZERO,
        Some(v) => parse_u256(v).map_err(|_| bad("value isn't a number"))?,
    };
    Ok(Call { to, data, value })
}

pub fn parse_address(v: &Value) -> Result<Address, Malformed> {
    v.as_str()
        .and_then(|s| Address::from_str(s).ok())
        .ok_or_else(|| bad(format!("{v} isn't an address")))
}

/// Not a quantity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotANumber;

/// A quantity: `0x` hex, a decimal string, or a JSON number.
pub fn parse_u256(v: &Value) -> Result<U256, NotANumber> {
    match v {
        Value::String(s) => {
            if let Some(hex) = s.strip_prefix("0x") {
                if hex.is_empty() {
                    return Ok(U256::ZERO);
                }
                U256::from_str_radix(hex, 16).map_err(|_| NotANumber)
            } else {
                U256::from_str_radix(s, 10).map_err(|_| NotANumber)
            }
        }
        Value::Number(n) => n.as_u64().map(U256::from).ok_or(NotANumber),
        _ => Err(NotANumber),
    }
}

#[cfg(test)]
mod tests {
    use {super::*, alloy::primitives::address};

    fn session_request(method: &str, params: Value) -> String {
        serde_json::json!({
            "id": 1, "jsonrpc": "2.0", "method": "wc_sessionRequest",
            "params": { "chainId": "eip155:1", "request": { "method": method, "params": params } }
        })
        .to_string()
    }

    #[test]
    fn parses_send_transaction() {
        let json = session_request(
            "eth_sendTransaction",
            serde_json::json!([{ "from": "0x1111111111111111111111111111111111111111", "to": "0x2222222222222222222222222222222222222222", "data": "0xabcdef01", "value": "0x10" }]),
        );
        let WcMessage::SessionRequest(req) = parse(&json, 5).unwrap() else {
            panic!()
        };
        assert_eq!(req.chain_id, 1);
        assert_eq!(
            req.account,
            address!("1111111111111111111111111111111111111111")
        );
        let Action::Transactions { calls } = req.action else {
            panic!()
        };
        assert_eq!(calls[0].value, U256::from(16));
        assert_eq!(calls[0].selector(), Some([0xab, 0xcd, 0xef, 0x01]));
    }

    #[test]
    fn refuses_contract_creation_and_7702() {
        let create = session_request(
            "eth_sendTransaction",
            serde_json::json!([{ "from": "0x1111111111111111111111111111111111111111", "data": "0x00" }]),
        );
        assert!(parse(&create, 0).is_err());
        let delegation = session_request(
            "eth_sendTransaction",
            serde_json::json!([{ "from": "0x1111111111111111111111111111111111111111", "to": "0x1111111111111111111111111111111111111111", "authorizationList": [{}] }]),
        );
        assert!(parse(&delegation, 0).is_err());
    }

    #[test]
    fn refuses_unknown_methods_and_non_evm_chains() {
        assert!(parse(&session_request("eth_sign", serde_json::json!([])), 0).is_err());
        let sol = serde_json::json!({"id":1,"jsonrpc":"2.0","method":"wc_sessionRequest","params":{"chainId":"solana:5eykt4UsFv8P8NJdTREpY1vzqKqZKvdp","request":{"method":"solana_signTransaction","params":{}}}});
        assert!(parse(&sol.to_string(), 0).is_err());
    }

    #[test]
    fn classifies_connections_housekeeping_and_responses() {
        assert!(matches!(
            parse(
                r#"{"id":1,"jsonrpc":"2.0","method":"wc_sessionCreate","params":{}}"#,
                0
            ),
            Ok(WcMessage::Connect { .. })
        ));
        assert!(matches!(
            parse(
                r#"{"id":1,"jsonrpc":"2.0","method":"wc_sessionPing","params":{}}"#,
                0
            ),
            Ok(WcMessage::Housekeeping { .. })
        ));
        assert!(matches!(
            parse(r#"{"id":1,"jsonrpc":"2.0","result":true}"#, 0),
            Ok(WcMessage::Response)
        ));
    }

    #[test]
    fn wallet_send_calls_chain_must_match() {
        let json = session_request(
            "wallet_sendCalls",
            serde_json::json!([{ "version": "2.0.0", "chainId": "0x2", "from": "0x1111111111111111111111111111111111111111", "calls": [{ "to": "0x2222222222222222222222222222222222222222" }] }]),
        );
        assert!(parse(&json, 0).is_err());
    }
}
