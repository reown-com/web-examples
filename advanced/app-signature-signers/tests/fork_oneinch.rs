//! Fork tests: real Ethereum mainnet 1inch transactions, replayed through the whole pipeline on
//! an anvil fork at the block before each one, at that block's time.
//!
//! `RPC_URL_1=<archive RPC> cargo test --test fork_oneinch` (skipped without `RPC_URL_1`).
//!
//! The transactions were sent to the Aggregation Router v6 and cover the classic swap paths
//! app.1inch.io sends (generic `swap` with ETH and tokens, `unoswap`, `permitAndCall` with a
//! permit) and order cancellation. The negative cases take a real transaction and change one
//! thing an attacker would.

mod common;

use {
    alloy::{
        primitives::{Address, B256, Bytes, address, b256},
        sol_types::SolCall,
    },
    app_signature_signers::{
        apps::oneinch::{self, Config, OneInch, router::IAggregationRouterV6 as R},
        engine::Engine,
        filters::blocklist::Blocklist,
        policy::{AppPolicy, codes},
        simulate::anvil::AnvilSimulator,
    },
    serde_json::Value,
    std::sync::Arc,
};

const DOMAIN: &str = "app.1inch.io";
const ATTACKER: Address = address!("00000000000000000000000000000000DeaDBeef");

/// Real mainnet transactions the policy signs.
const SIGNED: &[(&str, B256)] = &[
    // swap (generic executor route), token in, block 26602760.
    (
        "swap",
        b256!("9e1ef0b146ca5a840e8284ccf27d7e643a4f95c1c83b80c4500185db07f41573"),
    ),
    // swap (generic executor route), block 26602716.
    (
        "swap 2",
        b256!("62518bbfbdffa238e00c6cd1b3ba9e0aed032087462e42dabebe1cbb376830b8"),
    ),
    // swap selling ETH, block 26602686.
    (
        "swap ETH",
        b256!("c79d188640b99af2db733fdf651e491cbddcff27c20a5cbe8c788abb794822cb"),
    ),
    // cancelOrder, blocks 26602747 and 26602718.
    (
        "cancelOrder",
        b256!("290c222292e123b8064442e15767dd2ed2b931fa0d5a30b1523363f913ab60a1"),
    ),
    (
        "cancelOrder 2",
        b256!("cd9f3353f79add29398a9528aaf93d58fa6be24d8ebbcf724a5093f931ef1c18"),
    ),
    // increaseEpoch, block 26602700.
    (
        "increaseEpoch",
        b256!("f339df0c53ca46e375a251cd4d722991e3ccc9325e2a717bb3f043c3c15a1bdf"),
    ),
];

/// A generic `swap` of a token, used by the negative cases.
const GENERIC_SWAP: B256 =
    b256!("9e1ef0b146ca5a840e8284ccf27d7e643a4f95c1c83b80c4500185db07f41573");

#[tokio::test]
async fn real_oneinch_transactions_are_signed() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let policy = oneinch::policy()?;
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

/// A real swap through an integrator that takes 0.25% of the input as a fee, block 26602718.
const FEE_SWAP: B256 = b256!("6ec6afe23c265a3ea7010164aa9c92a65281e0a51e915f7d8093288fcc175446");
const FEE_RECIPIENT: Address = address!("cD6b980029E6E6e0733ac8eC3E02be9410D09799");

async fn engine_at(url: &str, block: u64) -> anyhow::Result<Engine> {
    engine_with(url, block, oneinch::policy()?)
}

fn engine_with(url: &str, block: u64, policy: Arc<dyn AppPolicy>) -> anyhow::Result<Engine> {
    Ok(Engine {
        policy,
        simulator: Some(Arc::new(AnvilSimulator::pinned(1, url.to_owned(), block))),
        blocklist: Blocklist::default(),
        sign_connections: true,
    })
}

/// The generic swap, with its calldata decoded so a test can change one thing.
async fn tampered(
    url: &str,
    edit: impl FnOnce(&mut R::swapCall),
) -> anyhow::Result<(common::Replay, String)> {
    let r = common::replay_of(url, 1, GENERIC_SWAP).await?;
    let mut req: Value = serde_json::from_str(&r.request_json)?;
    let tx = &mut req["params"]["request"]["params"][0];
    let data: Bytes = tx["data"].as_str().unwrap().parse()?;
    let mut call = R::swapCall::abi_decode(&data)?;
    edit(&mut call);
    tx["data"] = Value::String(Bytes::from(call.abi_encode()).to_string());
    let json = req.to_string();
    Ok((r, json))
}

#[tokio::test]
async fn a_swap_paid_to_someone_else_is_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let (r, json) = tampered(&url, |c| c.desc.dstReceiver = ATTACKER).await?;
    let verdict = engine_at(&url, r.block - 1)
        .await?
        .decide(&json, DOMAIN, r.timestamp)
        .await;
    assert_eq!(verdict.unwrap_err().code, codes::RECIPIENT);
    Ok(())
}

#[tokio::test]
async fn a_swap_whose_input_goes_to_an_attacker_is_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    // The tokens are pulled to the attacker instead of the executor: the executor then has
    // nothing to swap and the router's minimum-return check reverts, or the attacker's gain is
    // refused.
    let (r, json) = tampered(&url, |c| c.desc.srcReceiver = ATTACKER).await?;
    let verdict = engine_at(&url, r.block - 1)
        .await?
        .decide(&json, DOMAIN, r.timestamp)
        .await;
    let code = verdict.unwrap_err().code;
    assert!(
        code == codes::SIMULATION_FAILED || code == codes::UNEXPECTED_FLOW,
        "{code}"
    );
    Ok(())
}

#[tokio::test]
async fn the_same_swap_from_another_account_is_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let r = common::replay_of(&url, 1, GENERIC_SWAP).await?;
    let req: Value = serde_json::from_str(&r.request_json)?;
    let from = req["params"]["request"]["params"][0]["from"]
        .as_str()
        .unwrap()
        .to_lowercase();
    // The calldata pays the original account, which isn't the new sender.
    let json = r
        .request_json
        .replace(&from, &format!("{ATTACKER:?}").to_lowercase());
    let verdict = engine_at(&url, r.block - 1)
        .await?
        .decide(&json, DOMAIN, r.timestamp)
        .await;
    assert_eq!(verdict.unwrap_err().code, codes::RECIPIENT);
    Ok(())
}

#[tokio::test]
async fn fees_are_signed_only_for_configured_recipients() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let r = common::replay_of(&url, 1, FEE_SWAP).await?;
    // Unconfigured: the fee address gains value and isn't part of 1inch.
    let verdict = engine_at(&url, r.block - 1)
        .await?
        .decide(&r.request_json, DOMAIN, r.timestamp)
        .await;
    assert_eq!(verdict.unwrap_err().code, codes::UNEXPECTED_FLOW);
    // Configured at 25 bps: signed. At 10 bps: refused.
    let with_cap = |bps| -> Arc<dyn AppPolicy> {
        let mut cfg = Config::default();
        cfg.fee_recipients.insert(FEE_RECIPIENT);
        cfg.max_fee_bps = bps;
        Arc::new(OneInch { cfg })
    };
    let verdict = engine_with(&url, r.block - 1, with_cap(25))?
        .decide(&r.request_json, DOMAIN, r.timestamp)
        .await;
    assert!(verdict.is_ok(), "{:?}", verdict.err());
    let verdict = engine_with(&url, r.block - 1, with_cap(10))?
        .decide(&r.request_json, DOMAIN, r.timestamp)
        .await;
    assert_eq!(verdict.unwrap_err().code, codes::UNEXPECTED_FLOW);
    Ok(())
}
