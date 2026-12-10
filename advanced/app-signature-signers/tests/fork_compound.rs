//! Fork tests: real Ethereum mainnet Compound III transactions, replayed through the whole
//! pipeline on an anvil fork at the block before each one, at that block's time.
//!
//! `RPC_URL_1=<archive RPC> cargo test --test fork_compound` (skipped without `RPC_URL_1`).
//!
//! The transactions were picked from blocks 26598000-26602800 (Comet and Bulker traffic). The
//! negative cases take a real transaction and change one thing an attacker would.

mod common;

use {
    alloy::{
        primitives::{Address, B256, Bytes, U256, address, b256},
        sol_types::{SolCall, SolValue},
    },
    app_signature_signers::{
        apps::compound::{self, IBulker},
        engine::Engine,
        filters::blocklist::Blocklist,
        policy::codes,
        simulate::anvil::AnvilSimulator,
    },
    serde_json::Value,
    std::sync::Arc,
};

const DOMAIN: &str = "app.compound.finance";
const ATTACKER: Address = address!("00000000000000000000000000000000DeaDBeef");
/// Bulker `invoke(ACTION_SUPPLY_NATIVE_TOKEN)`, 2 ETH into cWETHv3.
const BULKER_SUPPLY_ETH: B256 =
    b256!("d550692d9a118608e194d6f88fdb6b6a1584f742017d7b60d6e8ca8d7f3aaa03");

/// Real mainnet transactions the policy signs.
const SIGNED: &[(&str, B256)] = &[
    (
        "cUSDCv3.supply",
        b256!("4f59ea78006210cc3fd0490d1ef093b138b0c87c59520d6a21c39f3c96e407ab"),
    ),
    (
        "cUSDCv3.withdraw",
        b256!("12d62a402933b14bbc00ad5f877252ce0681046c16905f88859498c7f1718d25"),
    ),
    (
        "cUSDTv3.supply",
        b256!("f106393b48b6a4abddf22496e1ec7fa95dffef202cc2a4ded233a476a7a2aa1e"),
    ),
    (
        "cUSDTv3.withdraw",
        b256!("b98540fd9f8972d6ebf8274ce3a4685bde3d78d2a85f85d29ee9e64766d38a3a"),
    ),
    (
        "cWETHv3.allow(bulker)",
        b256!("c16ffe34b2011a1a461a7be36861dff4e95b4ec237e5c6d262c51dd5232afda7"),
    ),
    ("bulker supply ETH", BULKER_SUPPLY_ETH),
];

#[tokio::test]
async fn real_compound_transactions_are_signed() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let policy = compound::policy()?;
    let mut refused = Vec::new();
    for (name, hash) in SIGNED {
        let verdict = common::decide(policy.clone(), &url, 1, *hash, DOMAIN).await?;
        if let Err(e) = verdict {
            refused.push(format!("{name} ({hash}): {e}"));
        }
    }
    assert!(refused.is_empty(), "refused:\n{}", refused.join("\n"));
    Ok(())
}

async fn engine_at(url: &str, block: u64) -> anyhow::Result<Engine> {
    Ok(Engine {
        policy: compound::policy()?,
        simulator: Some(Arc::new(AnvilSimulator::pinned(1, url.to_owned(), block))),
        blocklist: Blocklist::default(),
        sign_connections: true,
    })
}

#[tokio::test]
async fn a_bulker_supply_credited_to_someone_else_is_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let r = common::replay_of(&url, 1, BULKER_SUPPLY_ETH).await?;
    let mut req: Value = serde_json::from_str(&r.request_json)?;
    let tx = &mut req["params"]["request"]["params"][0];
    let data: Bytes = tx["data"].as_str().unwrap().parse()?;
    let mut call = IBulker::invokeCall::abi_decode(&data)?;
    let (comet, _, amount) = <(Address, Address, U256)>::abi_decode_params(&call.data[0])?;
    call.data[0] = (comet, ATTACKER, amount).abi_encode_params().into();
    tx["data"] = Value::String(Bytes::from(call.abi_encode()).to_string());
    let verdict = engine_at(&url, r.block - 1)
        .await?
        .decide(&req.to_string(), DOMAIN, r.timestamp)
        .await;
    assert_eq!(verdict.unwrap_err().code, codes::RECIPIENT);
    Ok(())
}

#[tokio::test]
async fn a_bulker_call_with_more_eth_than_it_supplies_is_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let r = common::replay_of(&url, 1, BULKER_SUPPLY_ETH).await?;
    let mut req: Value = serde_json::from_str(&r.request_json)?;
    req["params"]["request"]["params"][0]["value"] = Value::String("0x3782dace9d900000".into());
    let verdict = engine_at(&url, r.block - 1)
        .await?
        .decide(&req.to_string(), DOMAIN, r.timestamp)
        .await;
    assert_eq!(verdict.unwrap_err().code, codes::VALUE);
    Ok(())
}
