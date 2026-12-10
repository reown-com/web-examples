//! Fork tests: real Ethereum mainnet EigenLayer transactions, replayed through the whole pipeline
//! on an anvil fork at the block before each one, at that block's time.
//!
//! `RPC_URL_1=<archive RPC> cargo test --test fork_eigenlayer` (skipped without `RPC_URL_1`).
//!
//! The transactions were sent straight to EigenLayer's contracts (or the sender's own EigenPod)
//! from the staker's account, between blocks 26554843 and 26602626, one per flow. `startCheckpoint` is replayed
//! separately: see `start_checkpoint_needs_beacon_roots_in_the_simulator`. The negative
//! cases take a real transaction and change one thing an attacker would.

mod common;

use {
    alloy::{
        primitives::{Address, B256, Bytes, address, b256},
        sol_types::SolCall,
    },
    app_signature_signers::{
        apps::eigenlayer::{self, IDelegationManager, IRewardsCoordinator},
        engine::Engine,
        filters::blocklist::Blocklist,
        policy::codes,
        simulate::anvil::AnvilSimulator,
    },
    serde_json::Value,
    std::sync::Arc,
};

const DOMAIN: &str = "app.eigenlayer.xyz";
const ATTACKER: Address = address!("00000000000000000000000000000000DeaDBeef");

/// Real mainnet transactions the policy signs.
const SIGNED: &[(&str, B256)] = &[
    (
        "StrategyManager.depositIntoStrategy, block 26595559",
        b256!("bd981dedb5feb5a44e7581115028352d9043ad1c35c4a84b6dd0b0c795d7a823"),
    ),
    (
        "StrategyManager.depositIntoStrategy, block 26598623",
        b256!("6be60a0414d24ef61d21115d9bb66630ac3e4b0d026b149ec99811c346c8ca71"),
    ),
    (
        "DelegationManager.delegateTo, block 26595938",
        b256!("f9abeaf72e0ba1f1caa92bb701d96b213b2cea2e1bbd0216f228793f47bc4d3b"),
    ),
    (
        "DelegationManager.undelegate, block 26594246",
        b256!("0730bb2b161bfbe8217243d30d3edf3ba59ff9c17a9c727d897a57eec17ed657"),
    ),
    (
        "DelegationManager.queueWithdrawals, block 26593895",
        b256!("d143dad0afa08bf4c64f324017bc93c2620864fa87d381093c78fe9e08da0c52"),
    ),
    (
        "DelegationManager.completeQueuedWithdrawal, block 26596448",
        b256!("39ff1ce3012de44641a5b1889b185cce20efb3172785201a7906ad78a0bbe8c1"),
    ),
    (
        "DelegationManager.completeQueuedWithdrawals, block 26593579",
        b256!("ef7324548eae10c299284c49d17265dc62c36374e0f88887b1aa1f98ba25075b"),
    ),
    (
        "RewardsCoordinator.processClaim, block 26598267",
        b256!("3202475368d9f84904784f6f2bb808ddad1cec86634c159c706e0e91a901ed55"),
    ),
    (
        "RewardsCoordinator.processClaims, block 26554843",
        b256!("fab122fdc07c6643918612e0009bf4ef565e4f7fcf4e7ef0c051924177cfeff8"),
    ),
    (
        "EigenPodManager.createPod, block 26590804",
        b256!("8255f9468ec498986dd2556e5dbbe5b8c0905467ae387cf769c434ce4cdf1205"),
    ),
    (
        "EigenPod.verifyCheckpointProofs, block 26602626",
        b256!("b1cf3ba88995e1f9c50cac66b8eb80ba6b7471feff61a38c6242fabe1d764ff9"),
    ),
];

#[tokio::test]
async fn real_eigenlayer_transactions_are_signed() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let policy = eigenlayer::policy()?;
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
        policy: eigenlayer::policy()?,
        simulator: Some(Arc::new(AnvilSimulator::pinned(1, url.to_owned(), block))),
        blocklist: Blocklist::default(),
        sign_connections: true,
    })
}

/// A real transaction with its calldata rewritten by `edit`.
async fn tampered(
    url: &str,
    hash: B256,
    edit: impl FnOnce(Bytes) -> Bytes,
) -> anyhow::Result<(common::Replay, String)> {
    let r = common::replay_of(url, 1, hash).await?;
    let mut req: Value = serde_json::from_str(&r.request_json)?;
    let tx = &mut req["params"]["request"]["params"][0];
    let data: Bytes = tx["data"].as_str().unwrap().parse()?;
    tx["data"] = Value::String(edit(data).to_string());
    let json = req.to_string();
    Ok((r, json))
}

#[tokio::test]
async fn a_rewards_claim_paid_to_someone_else_is_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let hash = b256!("3202475368d9f84904784f6f2bb808ddad1cec86634c159c706e0e91a901ed55");
    let (r, json) = tampered(&url, hash, |d| {
        let mut c = IRewardsCoordinator::processClaimCall::abi_decode(&d).unwrap();
        c.recipient = ATTACKER;
        c.abi_encode().into()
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
async fn undelegating_someone_else_is_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let hash = b256!("0730bb2b161bfbe8217243d30d3edf3ba59ff9c17a9c727d897a57eec17ed657");
    let (r, json) = tampered(&url, hash, |_| {
        IDelegationManager::undelegateCall { staker: ATTACKER }
            .abi_encode()
            .into()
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
async fn completing_another_stakers_withdrawal_is_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let hash = b256!("39ff1ce3012de44641a5b1889b185cce20efb3172785201a7906ad78a0bbe8c1");
    let r = common::replay_of(&url, 1, hash).await?;
    // Statically the same request, sent by an account that isn't the withdrawal's staker.
    let req: Value = serde_json::from_str(&r.request_json)?;
    let from = req["params"]["request"]["params"][0]["from"]
        .as_str()
        .unwrap()
        .to_lowercase();
    let json = r.request_json.replacen(
        &format!("\"from\":\"{from}\""),
        &format!("\"from\":\"{}\"", format!("{ATTACKER:?}").to_lowercase()),
        1,
    );
    let verdict = engine_at(&url, r.block - 1)
        .await?
        .decide(&json, DOMAIN, r.timestamp)
        .await;
    assert_eq!(verdict.unwrap_err().code, codes::RECIPIENT);
    Ok(())
}

#[tokio::test]
async fn a_pod_call_from_someone_other_than_its_owner_is_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let hash = b256!("331e785d6c552311d8106e97e7f41d1ac49a38c70c9543e7d80bd2d59c29d0b6");
    let r = common::replay_of(&url, 1, hash).await?;
    let req: Value = serde_json::from_str(&r.request_json)?;
    let from = req["params"]["request"]["params"][0]["from"]
        .as_str()
        .unwrap()
        .to_lowercase();
    let json = r.request_json.replacen(
        &format!("\"from\":\"{from}\""),
        &format!("\"from\":\"{}\"", format!("{ATTACKER:?}").to_lowercase()),
        1,
    );
    let verdict = engine_at(&url, r.block - 1)
        .await?
        .decide(&json, DOMAIN, r.timestamp)
        .await;
    assert_eq!(verdict.unwrap_err().code, codes::CONTRACT);
    Ok(())
}

/// `startCheckpoint` and `verifyWithdrawalCredentials` read the parent beacon block root from the
/// EIP-4788 contract for the block they run in. An anvil fork doesn't write the real root for
/// the block it simulates, so the call reverts there and is refused (fail closed). The request
/// passes every static rule; a simulator that replays EIP-4788 (Tenderly) would sign it.
#[tokio::test]
async fn start_checkpoint_needs_beacon_roots_in_the_simulator() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let hash = b256!("331e785d6c552311d8106e97e7f41d1ac49a38c70c9543e7d80bd2d59c29d0b6");
    let verdict = common::decide(eigenlayer::policy()?, &url, 1, hash, DOMAIN).await?;
    assert_eq!(verdict.unwrap_err().code, codes::SIMULATION_FAILED);
    Ok(())
}

#[tokio::test]
async fn a_rewards_claimer_that_isnt_you_is_refused_by_default() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    // A real `setClaimerFor` to another address (block 26473843): signed only when that address
    // is in EIGENLAYER_CLAIMERS.
    let hash = b256!("6f24e2419fd1fa6253ce5a8cbc518ebb89c359b2f8eb47a0b7bc7cac8fc2b25c");
    let verdict = common::decide(eigenlayer::policy()?, &url, 1, hash, DOMAIN).await?;
    assert_eq!(verdict.unwrap_err().code, codes::RECIPIENT);
    Ok(())
}
