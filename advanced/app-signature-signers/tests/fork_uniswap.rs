//! Fork tests: real Ethereum mainnet Uniswap transactions, replayed through the whole pipeline
//! on an anvil fork at the block before each one, at that block's time.
//!
//! `RPC_URL_1=<archive RPC> cargo test --test fork_uniswap` (skipped without `RPC_URL_1`).
//!
//! The transactions were picked from blocks 26602647-26602649 and cover the shapes the Uniswap
//! interface sends: Universal Router swaps on v2/v3/v4 (incl. Permit2 permits and wraps), v4
//! position changes, WETH unwraps and token approvals to Permit2. The negative cases take a
//! real transaction and change one thing an attacker would.

mod common;

use {
    alloy::{
        primitives::{Address, B256, Bytes, U256, address, b256},
        providers::{Provider, ProviderBuilder},
        sol_types::SolCall,
    },
    app_signature_signers::{
        apps::uniswap::{self, universal_router::IUniversalRouter},
        engine::Engine,
        filters::blocklist::Blocklist,
        policy::codes,
        simulate::anvil::AnvilSimulator,
    },
    serde_json::Value,
    std::sync::Arc,
};

const DOMAIN: &str = "app.uniswap.org";
const ATTACKER: Address = address!("00000000000000000000000000000000DeaDBeef");

/// Real mainnet transactions the policy signs.
const SIGNED: &[(&str, B256)] = &[
    // Universal Router v2.0: PERMIT2_PERMIT, V4_SWAP, BALANCE_CHECK_ERC20.
    (
        "router v4 swap with permit",
        b256!("d1c5b10c15bb016ff93aa06dccba44291a590c45e5eec2cd561af7395b395678"),
    ),
    // Universal Router v2.0: PERMIT2_PERMIT, V4_SWAP, WRAP_ETH, V3_SWAP_EXACT_IN (mixed route).
    (
        "router mixed v4/v3 route",
        b256!("971dca57c33411f5ee61e62025a76e4750d2bc59a103afc3db636acc903ad45e"),
    ),
    // Universal Router v2.0: V4_SWAP alone.
    (
        "router v4 swap",
        b256!("356257ba9874db25d07017da608d463acb4c6097c58b6dc873748d62a51a0bb7"),
    ),
    // Universal Router v2.0: V4_SWAP, SWEEP.
    (
        "router v4 swap and sweep",
        b256!("422d13e11f56ce2271031e6093132ca8d356e870b71ae8f987fbf622cf95080e"),
    ),
    // Universal Router v2.1.2: V2_SWAP_EXACT_IN, V3_SWAP_EXACT_IN.
    (
        "router 2.1.2 v2 and v3 swaps",
        b256!("7b770a7077622445f038567a97d718cc9e136291dc470ab98a43bc9be18b1bee"),
    ),
    // v4 PositionManager.modifyLiquidities.
    (
        "v4 position change",
        b256!("37f6a43ab04e6b8d75c3d84e444c17d8fcdaf3b4ea6a030823ba33c838bfdb58"),
    ),
    (
        "v4 position change 2",
        b256!("8fea6fc3447294c1d26dffcb503f60f4a7f13a13d888177458ebf6ff81e2af51"),
    ),
    // WETH.withdraw.
    (
        "unwrap WETH",
        b256!("da68492be992c2827ec0c0be9d89655a52ea06c36f69e29ea145aae9ecf7825a"),
    ),
    // ERC-20 approve(Permit2, max).
    (
        "approve Permit2",
        b256!("829cf18ac35fcc11320d42804f5f1de7fd8d90c4ee548883c7c784c5bea62c77"),
    ),
];

#[tokio::test]
async fn real_uniswap_transactions_are_signed() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let policy = uniswap::policy()?;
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

/// The v2/v3 swap transaction, with its `execute` decoded so a test can change one thing.
async fn tampered(
    url: &str,
    edit: impl FnOnce(&mut IUniversalRouter::execute_0Call),
) -> anyhow::Result<(common::Replay, String)> {
    let hash = b256!("7b770a7077622445f038567a97d718cc9e136291dc470ab98a43bc9be18b1bee");
    let r = common::replay_of(url, 1, hash).await?;
    let mut req: Value = serde_json::from_str(&r.request_json)?;
    let tx = &mut req["params"]["request"]["params"][0];
    let data: Bytes = tx["data"].as_str().unwrap().parse()?;
    let mut call = IUniversalRouter::execute_0Call::abi_decode(&data)?;
    edit(&mut call);
    tx["data"] = Value::String(Bytes::from(call.abi_encode()).to_string());
    let json = req.to_string();
    Ok((r, json))
}

async fn engine_at(url: &str, block: u64) -> anyhow::Result<Engine> {
    Ok(Engine {
        policy: uniswap::policy()?,
        simulator: Some(Arc::new(AnvilSimulator::pinned(1, url.to_owned(), block))),
        blocklist: Blocklist::default(),
        sign_connections: true,
    })
}

#[tokio::test]
async fn the_same_swap_from_another_account_is_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let hash = b256!("7b770a7077622445f038567a97d718cc9e136291dc470ab98a43bc9be18b1bee");
    let r = common::replay_of(&url, 1, hash).await?;
    // The calldata pays the original account, which isn't the new sender.
    let json = r.request_json.replace(
        &format!("{:?}", tx_from(&url, hash).await?).to_lowercase(),
        &format!("{ATTACKER:?}").to_lowercase(),
    );
    let verdict = engine_at(&url, r.block - 1)
        .await?
        .decide(&json, DOMAIN, r.timestamp)
        .await;
    assert_eq!(verdict.unwrap_err().code, codes::RECIPIENT);
    Ok(())
}

#[tokio::test]
async fn a_swap_paid_to_someone_else_is_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    // The last swap's recipient becomes the attacker.
    let (r, json) = tampered(&url, |c| {
        let last = c.inputs.len() - 1;
        let mut input = c.inputs[last].to_vec();
        input[..32].copy_from_slice(ATTACKER.into_word().as_slice());
        c.inputs[last] = input.into();
    })
    .await?;
    let verdict = engine_at(&url, r.block - 1)
        .await?
        .decide(&json, DOMAIN, r.timestamp)
        .await;
    assert_eq!(verdict.unwrap_err().code, codes::RECIPIENT);
    Ok(())
}

#[tokio::test]
async fn a_stale_deadline_is_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let (r, json) = tampered(&url, |c| c.deadline = U256::from(1)).await?;
    let verdict = engine_at(&url, r.block - 1)
        .await?
        .decide(&json, DOMAIN, r.timestamp)
        .await;
    assert_eq!(verdict.unwrap_err().code, codes::DEADLINE);
    Ok(())
}

#[tokio::test]
async fn the_same_unwrap_from_an_account_without_weth_fails_simulation() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let hash = b256!("da68492be992c2827ec0c0be9d89655a52ea06c36f69e29ea145aae9ecf7825a");
    let r = common::replay_of(&url, 1, hash).await?;
    // Statically identical, but this account holds no WETH: the simulation reverts.
    let json = r.request_json.replace(
        &format!("{:?}", tx_from(&url, hash).await?).to_lowercase(),
        &format!("{ATTACKER:?}").to_lowercase(),
    );
    let verdict = engine_at(&url, r.block - 1)
        .await?
        .decide(&json, DOMAIN, r.timestamp)
        .await;
    assert_eq!(verdict.unwrap_err().code, codes::SIMULATION_FAILED);
    Ok(())
}

async fn tx_from(url: &str, hash: B256) -> anyhow::Result<Address> {
    let p = ProviderBuilder::new().connect_http(url.parse()?);
    let tx: Value = p
        .raw_request("eth_getTransactionByHash".into(), (hash,))
        .await?;
    Ok(tx["from"].as_str().unwrap().parse()?)
}
