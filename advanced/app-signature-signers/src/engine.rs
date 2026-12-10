//! The decision pipeline, independent of HTTP: `requestJson` in, sign or refuse out.
//!
//! 1. parse the JSON-RPC message ([`crate::request`]);
//! 2. connections, housekeeping and responses: the shared rules (and the app's `connect`);
//! 3. wallet requests: chain allowlist, blocklist, then the app's `inspect`;
//! 4. transactions: simulate (fail closed without a simulator), blocklist, the app's `evaluate`.

use {
    crate::{
        filters::{self, blocklist::Blocklist},
        policy::{AppPolicy, ConnectRequest, Inspection, Rejection, codes},
        request::{self, Action, Request, WcMessage},
        simulate::{SimulationResult, Simulator},
    },
    serde::Serialize,
    serde_json::Value,
    std::sync::Arc,
};

pub struct Engine {
    pub policy: Arc<dyn AppPolicy>,
    pub simulator: Option<Arc<dyn Simulator>>,
    pub blocklist: Blocklist,
    /// Sign connection requests (`SIGN_CONNECTIONS`, default on). Off: connections go out
    /// unsigned and the wallet shows no identity at connect time, only on signed requests. An
    /// app that can tell a signed-in user from a script (a session cookie) should gate here.
    pub sign_connections: bool,
}

/// What was approved, for the response and logs.
#[derive(Debug, Clone, Serialize)]
pub struct Approved {
    pub kind: &'static str,
    pub summary: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub simulation: Option<SimulationResult>,
}

impl Approved {
    fn plain(kind: &'static str, line: impl Into<String>) -> Self {
        Self {
            kind,
            summary: vec![line.into()],
            simulation: None,
        }
    }
}

impl Engine {
    /// Decides whether to sign `request_json` for `domain` at `now`.
    pub async fn decide(
        &self,
        request_json: &str,
        domain: &str,
        now: u64,
    ) -> Result<Approved, Rejection> {
        let msg =
            request::parse(request_json, now).map_err(|e| Rejection::new(codes::MALFORMED, e.0))?;
        match msg {
            WcMessage::Response => Ok(Approved::plain(
                "response",
                "a JSON-RPC response: prompts nothing",
            )),
            WcMessage::Housekeeping { method } => Ok(Approved::plain("housekeeping", method)),
            WcMessage::Connect { method, params } => {
                if !self.sign_connections {
                    return Err(Rejection::new(
                        codes::CONNECTION,
                        "this service doesn't sign connections",
                    ));
                }
                if method == "wc_sessionAuthenticate" {
                    check_authenticate(&params, domain)?;
                }
                self.policy.connect(&ConnectRequest {
                    method: &method,
                    params: &params,
                    domain,
                })?;
                Ok(Approved::plain("connection", method))
            }
            WcMessage::SessionRequest(req) => self.decide_request(&req).await,
        }
    }

    async fn decide_request(&self, req: &Request) -> Result<Approved, Rejection> {
        let chains = self.policy.chains();
        filters::chain(req.chain_id, &chains)?;
        match &req.action {
            Action::Informational { chain } => {
                if let Some(c) = chain {
                    filters::chain(*c, &chains)?;
                }
                return Ok(Approved::plain("informational", req.method.clone()));
            }
            Action::PersonalSign { message } => {
                self.blocklist.check_request(req)?;
                self.policy.personal_sign(req, message)?;
                return Ok(Approved::plain(
                    "personal_sign",
                    "message approved by the app's policy",
                ));
            }
            Action::TypedData(_) | Action::Transactions { .. } => {}
        }
        self.blocklist.check_request(req)?;
        let inspection: Inspection = self.policy.inspect(req)?;
        let Action::Transactions { calls } = &req.action else {
            return Ok(Approved {
                kind: "typed_data",
                summary: inspection.summary,
                simulation: None,
            });
        };
        if !inspection.simulate {
            return Ok(Approved {
                kind: "transaction",
                summary: inspection.summary,
                simulation: None,
            });
        }
        let simulator = self.simulator.as_ref().ok_or_else(|| {
            Rejection::new(
                codes::SIMULATION_UNAVAILABLE,
                "no simulator is configured: transactions aren't signed unsimulated",
            )
        })?;
        let sim = simulator
            .simulate(req.chain_id, req.account, calls)
            .await
            .map_err(|e| {
                Rejection::new(
                    codes::SIMULATION_UNAVAILABLE,
                    format!("simulation failed to run: {e}"),
                )
            })?;
        self.blocklist.check_simulation(&sim)?;
        self.policy.evaluate(req, &inspection, &sim)?;
        Ok(Approved {
            kind: "transaction",
            summary: inspection.summary,
            simulation: Some(sim),
        })
    }
}

/// `wc_sessionAuthenticate` (One-Click Auth) carries a SIWE-style payload the wallet signs. Its
/// `domain` and `aud` must be the domain the App Signature is for, or the app's identity would
/// vouch for a sign-in to another site.
fn check_authenticate(params: &Value, domain: &str) -> Result<(), Rejection> {
    let payload = &params["authPayload"];
    let reject = |m: String| Rejection::new(codes::CONNECTION, m);
    let host = |s: &str| {
        url::Url::parse(s)
            .ok()
            .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
    };
    let d = payload["domain"]
        .as_str()
        .ok_or_else(|| reject("authPayload without domain".into()))?;
    // `domain` is an RFC 3986 authority (host[:port]).
    let d_host = d.split(':').next().unwrap_or_default().to_ascii_lowercase();
    if d_host != domain {
        return Err(reject(format!("sign-in for {d}, not {domain}")));
    }
    let aud = payload["aud"]
        .as_str()
        .or(payload["uri"].as_str())
        .ok_or_else(|| reject("authPayload without aud".into()))?;
    if host(aud).as_deref() != Some(domain) {
        return Err(reject(format!("sign-in audience {aud} isn't on {domain}")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authenticate_must_be_for_this_domain() {
        let ok = serde_json::json!({"authPayload": {"domain": "app.uniswap.org", "aud": "https://app.uniswap.org/swap"}});
        assert!(check_authenticate(&ok, "app.uniswap.org").is_ok());
        let other = serde_json::json!({"authPayload": {"domain": "evil.example", "aud": "https://app.uniswap.org"}});
        assert!(check_authenticate(&other, "app.uniswap.org").is_err());
        let aud = serde_json::json!({"authPayload": {"domain": "app.uniswap.org", "aud": "https://evil.example"}});
        assert!(check_authenticate(&aud, "app.uniswap.org").is_err());
    }
}
