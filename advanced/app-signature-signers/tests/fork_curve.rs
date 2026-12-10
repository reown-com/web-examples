//! Fork tests: real Ethereum mainnet curve.finance transactions, replayed through the whole
//! pipeline on an anvil fork at the block before each one, at that block's time.
//!
//! `RPC_URL_1=<archive RPC> cargo test --test fork_curve` (skipped without `RPC_URL_1`).
//!
//! The pools and LlamaLend market the transactions touch come from the saved Curve API extract
//! in `src/apps/curve/testdata/` (what `CURVE_API_POOLS` / `CURVE_API_LENDING` load in
//! production). The negative cases take a real transaction and change one thing an attacker
//! would.

mod common;

use {
    alloy::primitives::{Address, B256, Bytes, U256, address, b256},
    alloy::sol_types::SolCall,
    app_signature_signers::{
        apps::curve::{
            Curve,
            registry::Registry,
            router::{IRouterNG, decode},
        },
        engine::Engine,
        filters::blocklist::Blocklist,
        policy::{AppPolicy, codes},
        request::Call,
        simulate::anvil::AnvilSimulator,
    },
    serde_json::Value,
    std::sync::Arc,
};

const DOMAIN: &str = "www.curve.finance";
const ATTACKER: Address = address!("00000000000000000000000000000000DeaDBeef");
const ROUTER: Address = address!("45312ea0eFf7E09C83CBE249fa1d7598c4C8cd4e");

/// Real mainnet transactions the policy signs, one per curve.finance flow.
const SIGNED: &[(&str, B256)] = &[
    // Block 26602577.
    (
        "Router NG swap (stable-ng pool)",
        b256!("d534e08344e211712812ed1e78c0e861bd1e5856d8c1293a82a8aebc808817c0"),
    ),
    // Block 26602322.
    (
        "Router NG ETH swap (crypto pool)",
        b256!("241238ef93400ef447907d0a631cf7752e6a462677ef3f8b99fc239f87f929d4"),
    ),
    // Block 26602132.
    (
        "tricrypto exchange with ETH",
        b256!("60912018dc1254afda1523f3e288c9b36f5bed809c355a4f5776f0fc4df4ae4f"),
    ),
    // Block 26580604.
    (
        "add liquidity",
        b256!("49b25e34ad9ca199eda0078c8097844cfdb9f5524f33d1229e27051b4a16fdc3"),
    ),
    // Block 26565648.
    (
        "remove liquidity, one coin",
        b256!("23f2336b0f97b5b553dd2402dd500a43c445c3b5a723256309c757b5e455ab1d"),
    ),
    // Block 26600799.
    (
        "deposit and stake",
        b256!("9370a6e1f89201b057bcf94d66363587d6a334d3c6e45f3da8bae27681885335"),
    ),
    // Block 26602528.
    (
        "claim CRV (Minter.mint)",
        b256!("53ea522ff1f11728d96648b5d8a83a966543f3c9f7846d64404842fdea0c1106"),
    ),
    // Block 26602674.
    (
        "claim veCRV fees (crvUSD)",
        b256!("c3749f4267d93a2680d9684bedaad4c542603ec3d8d9f82ca3c65ec646bc4a12"),
    ),
    // Block 26590616.
    (
        "veCRV create_lock",
        b256!("da401f67930d59d5367ff5b349425ca3f7ad59b28b56c4ae0f24f8eae9d3f69f"),
    ),
    // Block 26600147.
    (
        "veCRV increase_unlock_time",
        b256!("36e7ca785a070c947fee913f538b1a2784f8074a62896a814c24979e413ca6f2"),
    ),
    // Block 26549236.
    (
        "crvUSD create_loan (wstETH)",
        b256!("cba3b91e6423b7a659004124427003c7bd2a0c0516feeb279256d1a63ff17b87"),
    ),
    // Block 26587248.
    (
        "crvUSD repay",
        b256!("73e870bb1b188b9ed06832038150444a0587f03416e4401fc5ab3a3316a05a50"),
    ),
    // Block 26600284.
    (
        "scrvUSD deposit",
        b256!("41e86b071c744c752b1f517dc1541b2cd3bbcfe96dc9084a686201ffd3ba5cd0"),
    ),
    // Block 26601940.
    (
        "scrvUSD redeem",
        b256!("e4993447f01ada4f1edc2dab24793cf56949e58676d2f56066adb03cc5b74bd7"),
    ),
    // Block 26599328.
    (
        "approve crvUSD to Router NG",
        b256!("6edebd6a93ced75bfe3b4db4f5eaeeec1eebb339f3d4d3c31faa9dff2a0b50c4"),
    ),
    // Block 26549905.
    (
        "3pool gauge withdraw",
        b256!("fcd720085c86e1c483a201895c9c8fd78af0f090d213b140e8f78945a0e5a5d1"),
    ),
];

fn policy() -> Arc<dyn AppPolicy> {
    let mut registry = Registry::default();
    registry.load_pools(
        &serde_json::from_str(include_str!("../src/apps/curve/testdata/pools.json")).unwrap(),
    );
    registry.load_lending(
        &serde_json::from_str(include_str!("../src/apps/curve/testdata/lending.json")).unwrap(),
    );
    Arc::new(Curve { registry })
}

#[tokio::test]
async fn real_curve_transactions_are_signed() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    for (name, hash) in SIGNED {
        let verdict = common::decide(policy(), &url, 1, *hash, DOMAIN).await?;
        assert!(
            verdict.is_ok(),
            "{name} ({hash}) was refused: {:?}",
            verdict.err()
        );
    }
    Ok(())
}

async fn engine_at(url: &str, block: u64) -> Engine {
    Engine {
        policy: policy(),
        simulator: Some(Arc::new(AnvilSimulator::pinned(1, url.to_owned(), block))),
        blocklist: Blocklist::default(),
        sign_connections: true,
    }
}

const ROUTER_SWAP: B256 = b256!("d534e08344e211712812ed1e78c0e861bd1e5856d8c1293a82a8aebc808817c0");

#[tokio::test]
async fn a_router_swap_paid_to_someone_else_is_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let r = common::replay_of(&url, 1, ROUTER_SWAP).await?;
    let mut req: Value = serde_json::from_str(&r.request_json)?;
    let tx = &mut req["params"]["request"]["params"][0];
    let data: Bytes = tx["data"].as_str().unwrap().parse()?;
    let x = decode(&Call {
        to: ROUTER,
        data,
        value: U256::ZERO,
    })
    .unwrap();
    let c = IRouterNG::exchange_2Call {
        _route: x.route,
        _swap_params: x.params,
        _amount: x.amount,
        _expected: x.expected,
        _pools: x.pools,
        _receiver: ATTACKER,
    };
    tx["data"] = Value::String(Bytes::from(c.abi_encode()).to_string());
    let verdict = engine_at(&url, r.block - 1)
        .await
        .decide(&req.to_string(), DOMAIN, r.timestamp)
        .await;
    assert_eq!(verdict.unwrap_err().code, codes::RECIPIENT);
    Ok(())
}

#[tokio::test]
async fn the_same_lock_from_an_account_without_crv_fails_simulation() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let hash = b256!("da401f67930d59d5367ff5b349425ca3f7ad59b28b56c4ae0f24f8eae9d3f69f");
    let r = common::replay_of(&url, 1, hash).await?;
    let mut req: Value = serde_json::from_str(&r.request_json)?;
    req["params"]["request"]["params"][0]["from"] = Value::String(format!("{ATTACKER:?}"));
    let verdict = engine_at(&url, r.block - 1)
        .await
        .decide(&req.to_string(), DOMAIN, r.timestamp)
        .await;
    assert_eq!(verdict.unwrap_err().code, codes::SIMULATION_FAILED);
    Ok(())
}

#[tokio::test]
async fn a_stale_lock_is_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let hash = b256!("da401f67930d59d5367ff5b349425ca3f7ad59b28b56c4ae0f24f8eae9d3f69f");
    let r = common::replay_of(&url, 1, hash).await?;
    // Evaluated five years later, the same unlock time is in the past.
    let verdict = engine_at(&url, r.block - 1)
        .await
        .decide(&r.request_json, DOMAIN, r.timestamp + 5 * 365 * 86400)
        .await;
    assert_eq!(verdict.unwrap_err().code, codes::DEADLINE);
    Ok(())
}
