//! Fork-test helpers: replay a real transaction through the whole pipeline (parse, policy,
//! anvil fork at the block before it, flow checks), as if the app's frontend had asked for it.
//!
//! Needs `RPC_URL_<chainId>` pointing at an archive node (forking at old blocks needs historical
//! state). Without it, fork tests print a note and pass.

#![allow(dead_code)]

use {
    alloy::{
        primitives::B256,
        providers::{Provider, ProviderBuilder},
    },
    app_signature_signers::{
        engine::{Approved, Engine},
        filters::blocklist::Blocklist,
        policy::{AppPolicy, Rejection},
        simulate::anvil::AnvilSimulator,
    },
    serde_json::{Value, json},
    std::sync::Arc,
};

pub fn rpc(chain_id: u64) -> Option<String> {
    let url = std::env::var(format!("RPC_URL_{chain_id}"))
        .ok()
        .filter(|u| !u.is_empty());
    if url.is_none() {
        eprintln!("RPC_URL_{chain_id} isn't set: skipping fork test");
    }
    url
}

/// What a frontend would have sent for a mined transaction.
pub struct Replay {
    pub request_json: String,
    pub block: u64,
    pub timestamp: u64,
}

pub async fn replay_of(url: &str, chain_id: u64, hash: B256) -> anyhow::Result<Replay> {
    let p = ProviderBuilder::new().connect_http(url.parse()?);
    let tx: Value = p
        .raw_request("eth_getTransactionByHash".into(), (hash,))
        .await?;
    anyhow::ensure!(!tx.is_null(), "transaction {hash} not found");
    let block = u64::from_str_radix(
        tx["blockNumber"]
            .as_str()
            .unwrap_or("0x0")
            .trim_start_matches("0x"),
        16,
    )?;
    let b: Value = p
        .raw_request(
            "eth_getBlockByNumber".into(),
            (format!("0x{block:x}"), false),
        )
        .await?;
    let timestamp = u64::from_str_radix(
        b["timestamp"]
            .as_str()
            .unwrap_or("0x0")
            .trim_start_matches("0x"),
        16,
    )?;
    let request = json!({
        "id": 1, "jsonrpc": "2.0", "method": "wc_sessionRequest",
        "params": {
            "chainId": format!("eip155:{chain_id}"),
            "request": { "method": "eth_sendTransaction", "params": [{
                "from": tx["from"], "to": tx["to"], "data": tx["input"], "value": tx["value"],
            }]}
        }
    });
    Ok(Replay {
        request_json: request.to_string(),
        block,
        timestamp,
    })
}

/// Runs `hash` through `policy` on a fork at the block before it, at the block's own time.
pub async fn decide(
    policy: Arc<dyn AppPolicy>,
    url: &str,
    chain_id: u64,
    hash: B256,
    domain: &str,
) -> anyhow::Result<Result<Approved, Rejection>> {
    let r = replay_of(url, chain_id, hash).await?;
    let engine = Engine {
        policy,
        simulator: Some(Arc::new(AnvilSimulator::pinned(
            chain_id,
            url.to_owned(),
            r.block - 1,
        ))),
        blocklist: Blocklist::default(),
        sign_connections: true,
    };
    Ok(engine.decide(&r.request_json, domain, r.timestamp).await)
}
