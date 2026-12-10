//! Fork tests: real Ethereum mainnet CoW Swap transactions, replayed through the whole pipeline
//! on an anvil fork at the block before each one, at that block's time.
//!
//! `RPC_URL_1=<archive RPC> cargo test --test fork_cow` (skipped without `RPC_URL_1`).
//!
//! Orders themselves are EIP-712 signatures (no transaction); they're covered by the static
//! tests in `src/apps/cow/tests.rs`. These cover the on-chain flows: eth-flow orders, approvals
//! to the vault relayer and on-chain cancellations. The negative cases take a real transaction
//! and change one thing an attacker would.

mod common;

use {
    alloy::{
        primitives::{Address, B256, Bytes, address, b256},
        sol_types::SolCall,
    },
    app_signature_signers::{
        apps::cow::{self, orders::ICoWSwapEthFlow},
        engine::Engine,
        filters::blocklist::Blocklist,
        policy::codes,
        simulate::anvil::AnvilSimulator,
    },
    serde_json::Value,
    std::sync::Arc,
};

const DOMAIN: &str = "swap.cow.fi";
const ATTACKER: Address = address!("00000000000000000000000000000000DeaDBeef");
/// Eth-flow `createOrder` (sell ETH for a token), block 26602680.
const ETH_FLOW_ORDER: B256 =
    b256!("dd95b24eaa6c1a2020e86ab205158ab57b8469966c9da7cbbc14753331d4e486");

/// Real mainnet transactions the policy signs.
const SIGNED: &[(&str, B256)] = &[
    ("eth-flow order", ETH_FLOW_ORDER),
    // Eth-flow `createOrder`, block 26602635.
    (
        "eth-flow order 2",
        b256!("e6a786f5af61c461d75480e2178ef309468226893a034d967fa232b4bf447832"),
    ),
    // Eth-flow `createOrder`, block 26602603.
    (
        "eth-flow order 3",
        b256!("b541e84521caad2595845828a76b70046ab793405cf8dee0040a833a2c7b8e83"),
    ),
    // USDC `approve(GPv2VaultRelayer, amount)`, block 26600023.
    (
        "approve the vault relayer",
        b256!("01934dd1b2cca49260e06b70e47476ec1901249f53cee88735bb1e2d17410389"),
    ),
    // GPv2Settlement `invalidateOrder(uid)` of a limit order, block 26602239.
    (
        "cancel an order on-chain",
        b256!("be0fd3407a429163b380879ccf82144bfdf540d190b4c13b8af97e3f6fcfdd8b"),
    ),
];

#[tokio::test]
async fn real_cow_transactions_are_signed() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let policy = cow::policy()?;
    for (name, hash) in SIGNED {
        let verdict = common::decide(policy.clone(), &url, 1, *hash, DOMAIN).await?;
        assert!(
            verdict.is_ok(),
            "{name} ({hash}) was refused: {:?}",
            verdict.err()
        );
    }
    Ok(())
}

async fn engine_at(url: &str, block: u64) -> anyhow::Result<Engine> {
    Ok(Engine {
        policy: cow::policy()?,
        simulator: Some(Arc::new(AnvilSimulator::pinned(1, url.to_owned(), block))),
        blocklist: Blocklist::default(),
        sign_connections: true,
    })
}

/// The eth-flow order, with its `createOrder` decoded so a test can change one thing.
async fn tampered(
    url: &str,
    edit: impl FnOnce(&mut ICoWSwapEthFlow::createOrderCall),
) -> anyhow::Result<(common::Replay, String)> {
    let r = common::replay_of(url, 1, ETH_FLOW_ORDER).await?;
    let mut req: Value = serde_json::from_str(&r.request_json)?;
    let tx = &mut req["params"]["request"]["params"][0];
    let data: Bytes = tx["data"].as_str().unwrap().parse()?;
    let mut call = ICoWSwapEthFlow::createOrderCall::abi_decode(&data)?;
    edit(&mut call);
    tx["data"] = Value::String(Bytes::from(call.abi_encode()).to_string());
    let json = req.to_string();
    Ok((r, json))
}

#[tokio::test]
async fn an_eth_flow_order_paying_someone_else_is_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let (r, json) = tampered(&url, |c| c.order.receiver = ATTACKER).await?;
    let verdict = engine_at(&url, r.block - 1)
        .await?
        .decide(&json, DOMAIN, r.timestamp)
        .await;
    assert_eq!(verdict.unwrap_err().code, codes::RECIPIENT);
    Ok(())
}

#[tokio::test]
async fn an_eth_flow_order_with_a_far_deadline_is_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let (r, json) = tampered(&url, |c| c.order.validTo = u32::MAX).await?;
    let verdict = engine_at(&url, r.block - 1)
        .await?
        .decide(&json, DOMAIN, r.timestamp)
        .await;
    assert_eq!(verdict.unwrap_err().code, codes::DEADLINE);
    Ok(())
}

#[tokio::test]
async fn cancelling_someone_elses_order_is_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let hash = b256!("be0fd3407a429163b380879ccf82144bfdf540d190b4c13b8af97e3f6fcfdd8b");
    let r = common::replay_of(&url, 1, hash).await?;
    // Only `from` changes: the uid still names the original owner.
    let mut req: Value = serde_json::from_str(&r.request_json)?;
    req["params"]["request"]["params"][0]["from"] = Value::String(format!("{ATTACKER:?}"));
    let verdict = engine_at(&url, r.block - 1)
        .await?
        .decide(&req.to_string(), DOMAIN, r.timestamp)
        .await;
    assert_eq!(verdict.unwrap_err().code, codes::RECIPIENT);
    Ok(())
}
