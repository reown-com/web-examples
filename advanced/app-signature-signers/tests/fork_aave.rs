//! Fork tests: real Ethereum mainnet Aave transactions, replayed through the whole pipeline on
//! an anvil fork at the block before each one, at that block's time.
//!
//! `RPC_URL_1=<archive RPC> cargo test --test fork_aave` (skipped without `RPC_URL_1`).
//!
//! The transactions were picked from blocks 26596700-26598400 (Pool, WETH gateway and approval
//! traffic, referral code 0). The negative cases take a real transaction and change one thing an
//! attacker would.

mod common;

use {
    alloy::{
        primitives::{Address, B256, Bytes, address, b256},
        sol_types::SolCall,
    },
    app_signature_signers::{
        apps::aave::{self, pool::IPool},
        engine::Engine,
        filters::blocklist::Blocklist,
        policy::codes,
        simulate::anvil::AnvilSimulator,
    },
    serde_json::Value,
    std::sync::Arc,
};

const DOMAIN: &str = "app.aave.com";
const ATTACKER: Address = address!("00000000000000000000000000000000DeaDBeef");

/// Real mainnet transactions the policy signs.
const SIGNED: &[(&str, B256)] = &[
    (
        "Pool.supply (Core)",
        b256!("2515b0672b38f70cdc0b84ef550c7b67d3734d271c7603195d8389a621e8bed1"),
    ),
    (
        "Pool.supplyWithPermit",
        b256!("dcb4ef2f8a6458643387c3432fd90c20f62df54c24fe010e453f620ef8ff3473"),
    ),
    (
        "Pool.borrow",
        b256!("643c25d58aa8ba34f26091f1318c4bf99a9177c8b8a6ccce9c9d3bccfebd463b"),
    ),
    (
        "Pool.repay",
        b256!("de347c7d3b343edd22170eae290e7a818c3a97a20c1b296f5cacf1afad3393e5"),
    ),
    (
        "Pool.repayWithPermit",
        b256!("af6c294874041186d656c1d51c56ae69e84e066f9f8754e9d8fb5259f0ed0c4e"),
    ),
    (
        "Pool.withdraw",
        b256!("9a5cf0941935ec6a04b17a81630232ebbc552725a5e5f9b0bae9ab92f8325b49"),
    ),
    (
        "gateway.depositETH",
        b256!("e8b09933fe38343844e8726fcd964b8ac3e001707d95c3b34841d569f420a0ef"),
    ),
    (
        "gateway.withdrawETH",
        b256!("bb432baec041e7511003e23221c3b4287711ebc7e3996bbe21284025cab15752"),
    ),
    (
        "gateway.repayETH",
        b256!("e466a8f5f226ea34dc41aa0d1d362a74208debd14ad9b8454a248c179c8e3d18"),
    ),
    (
        "gateway.borrowETH",
        b256!("20d9dabaf6ada28a6ccc9cdae1ea53fe72a4cd6c1ba2808098c2f07eaeb70e14"),
    ),
    (
        "approve the Pool",
        b256!("9bbb2747dd0ce73ae2dd2d4febdd59b0892b269765e705af356cd87b759f3b74"),
    ),
    (
        "approve aWETH to the gateway",
        b256!("9d7f3144ccdcde2d06826147ff67d567af0fcbee277987ba7c7254e43985a1ce"),
    ),
];

#[tokio::test]
async fn real_aave_transactions_are_signed() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let policy = aave::policy()?;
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
        policy: aave::policy()?,
        simulator: Some(Arc::new(AnvilSimulator::pinned(1, url.to_owned(), block))),
        blocklist: Blocklist::default(),
        sign_connections: true,
    })
}

/// The `supply` transaction with its calldata decoded so a test can change one thing.
async fn tampered_supply(
    url: &str,
    edit: impl FnOnce(&mut IPool::supplyCall),
) -> anyhow::Result<(common::Replay, String)> {
    let r = common::replay_of(url, 1, SIGNED[0].1).await?;
    let mut req: Value = serde_json::from_str(&r.request_json)?;
    let tx = &mut req["params"]["request"]["params"][0];
    let data: Bytes = tx["data"].as_str().unwrap().parse()?;
    let mut call = IPool::supplyCall::abi_decode(&data)?;
    edit(&mut call);
    tx["data"] = Value::String(Bytes::from(call.abi_encode()).to_string());
    let json = req.to_string();
    Ok((r, json))
}

#[tokio::test]
async fn a_supply_credited_to_someone_else_is_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let (r, json) = tampered_supply(&url, |c| c.onBehalfOf = ATTACKER).await?;
    let verdict = engine_at(&url, r.block - 1)
        .await?
        .decide(&json, DOMAIN, r.timestamp)
        .await;
    assert_eq!(verdict.unwrap_err().code, codes::RECIPIENT);
    Ok(())
}

#[tokio::test]
async fn a_supply_with_a_foreign_referral_code_is_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let (r, json) = tampered_supply(&url, |c| c.referralCode = 77).await?;
    let verdict = engine_at(&url, r.block - 1)
        .await?
        .decide(&json, DOMAIN, r.timestamp)
        .await;
    assert_eq!(verdict.unwrap_err().code, codes::UNEXPECTED_FLOW);
    Ok(())
}

#[tokio::test]
async fn a_supply_of_a_token_that_isnt_a_reserve_is_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let (r, json) = tampered_supply(&url, |c| c.asset = ATTACKER).await?;
    let verdict = engine_at(&url, r.block - 1)
        .await?
        .decide(&json, DOMAIN, r.timestamp)
        .await;
    assert_eq!(verdict.unwrap_err().code, "aave_unknown_reserve");
    Ok(())
}

#[tokio::test]
async fn the_same_supply_from_an_account_without_the_tokens_fails_simulation() -> anyhow::Result<()>
{
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let r = common::replay_of(&url, 1, SIGNED[0].1).await?;
    let mut req: Value = serde_json::from_str(&r.request_json)?;
    let tx = &mut req["params"]["request"]["params"][0];
    let data: Bytes = tx["data"].as_str().unwrap().parse()?;
    let mut call = IPool::supplyCall::abi_decode(&data)?;
    call.onBehalfOf = ATTACKER;
    tx["data"] = Value::String(Bytes::from(call.abi_encode()).to_string());
    tx["from"] = Value::String(format!("{ATTACKER:?}"));
    let verdict = engine_at(&url, r.block - 1)
        .await?
        .decide(&req.to_string(), DOMAIN, r.timestamp)
        .await;
    assert_eq!(verdict.unwrap_err().code, codes::SIMULATION_FAILED);
    Ok(())
}
