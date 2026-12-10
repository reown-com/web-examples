//! Fork tests: real Ethereum mainnet Lido transactions, replayed through the whole pipeline on
//! an anvil fork at the block before each one, at that block's time.
//!
//! `RPC_URL_1=<archive RPC> cargo test --test fork_lido` (skipped without `RPC_URL_1`).
//!
//! The transactions were picked from blocks 26599083-26602570, sent by EOAs straight to Lido's
//! contracts, with stake.lido.fi's own shapes: `submit` and `stakeETH` with the widget's default
//! referral (`0x11d0…11d0`), approvals to wstETH and the queue, a withdrawal permit with the
//! widget's one-day deadline (ending in 999). The negative cases change one thing an attacker
//! would.

mod common;

use {
    alloy::{
        primitives::{Address, B256, Bytes, address, b256},
        sol_types::SolCall,
    },
    app_signature_signers::{
        apps::lido::{self, ILido, withdrawals::IWithdrawalQueue},
        engine::Engine,
        filters::blocklist::Blocklist,
        policy::codes,
        simulate::anvil::AnvilSimulator,
    },
    serde_json::Value,
    std::sync::Arc,
};

const DOMAIN: &str = "stake.lido.fi";
const ATTACKER: Address = address!("00000000000000000000000000000000DeaDBeef");

const SUBMIT: B256 = b256!("c0e487df23a384f66351daa6f4103c03f808302f2495f81d454751b1b4ef35d0");
const REQUEST: B256 = b256!("da8c2c4c83de7988cd31db1471d23a2fa5a6866b9a9ebb3f6bbdb3da2ca0ba60");
const CLAIM: B256 = b256!("d2fa47fc5ac1f57e42a6b518cc654a249b9a6a98d8d1338a4deef96da7624092");

/// Real mainnet transactions the policy signs.
const SIGNED: &[(&str, B256)] = &[
    ("stake: submit(0x11d0…11d0), block 26600835", SUBMIT),
    (
        "wrap ETH: WstETHReferralStaker.stakeETH, block 26601109",
        b256!("0751284be8a291b140b8e62f018e334927b53c51ef6761c66212bdd8b912533f"),
    ),
    (
        "ETH sent to wstETH, block 26601690",
        b256!("803a54d1efa1f34140779d2ca5a76f81e608943cb56dc6e52962b46a0ababf95"),
    ),
    (
        "approve stETH for wstETH, block 26600850",
        b256!("68a38def54436c7aa6da6e66b447d93bb36d4c49ffe8ea77348759197d365017"),
    ),
    (
        "wrap stETH, block 26600852",
        b256!("0e8c73930d073653fc3a390c78bf5c023f5eba1b584da8ec87f85637f947d378"),
    ),
    (
        "unwrap wstETH, block 26602570",
        b256!("1bee7ccc08e9926235fca43a278de218d0ecb8737efeaea9c1856f8ec7ab7c1d"),
    ),
    (
        "approve stETH for the withdrawal queue, block 26600172",
        b256!("54a01e67e21f91f969d1a17e9fa634d2baa87be60528fdc33454cbb37da66711"),
    ),
    ("requestWithdrawals, block 26599083", REQUEST),
    (
        "requestWithdrawalsWithPermit, block 26599259",
        b256!("897b1b6251727fa8867fd98199dd7dccd623f546ea8d5748b9d06fee6ad2ac46"),
    ),
    ("claimWithdrawals, block 26599898", CLAIM),
];

#[tokio::test]
async fn real_lido_transactions_are_signed() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let policy = lido::policy()?;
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
        policy: lido::policy()?,
        simulator: Some(Arc::new(AnvilSimulator::pinned(1, url.to_owned(), block))),
        blocklist: Blocklist::default(),
        sign_connections: true,
    })
}

/// A real transaction with its calldata changed by `edit`, or its sender replaced.
async fn tampered(
    url: &str,
    hash: B256,
    edit: impl FnOnce(&Bytes) -> Option<Bytes>,
    sender: Option<Address>,
) -> anyhow::Result<codes_result::Verdict> {
    let r = common::replay_of(url, 1, hash).await?;
    let mut req: Value = serde_json::from_str(&r.request_json)?;
    let tx = &mut req["params"]["request"]["params"][0];
    let data: Bytes = tx["data"].as_str().unwrap().parse()?;
    if let Some(d) = edit(&data) {
        tx["data"] = Value::String(d.to_string());
    }
    if let Some(s) = sender {
        tx["from"] = Value::String(format!("{s:?}"));
    }
    Ok(engine_at(url, r.block - 1)
        .await?
        .decide(&req.to_string(), DOMAIN, r.timestamp)
        .await
        .map(|_| ())
        .map_err(|e| e.code))
}

mod codes_result {
    pub type Verdict = Result<(), &'static str>;
}

#[tokio::test]
async fn a_stake_with_a_strangers_referral_is_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let v = tampered(
        &url,
        SUBMIT,
        |_| {
            Some(
                ILido::submitCall {
                    _referral: ATTACKER,
                }
                .abi_encode()
                .into(),
            )
        },
        None,
    )
    .await?;
    assert_eq!(v.unwrap_err(), "lido_unknown_referral");
    Ok(())
}

#[tokio::test]
async fn a_withdrawal_request_owned_by_someone_else_is_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let v = tampered(
        &url,
        REQUEST,
        |d| {
            let mut c = IWithdrawalQueue::requestWithdrawalsCall::abi_decode(d).ok()?;
            c._owner = ATTACKER;
            Some(c.abi_encode().into())
        },
        None,
    )
    .await?;
    assert_eq!(v.unwrap_err(), codes::RECIPIENT);
    Ok(())
}

#[tokio::test]
async fn a_claim_paid_to_someone_else_is_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let v = tampered(
        &url,
        CLAIM,
        |d| {
            let c = IWithdrawalQueue::claimWithdrawalsCall::abi_decode(d).ok()?;
            Some(
                IWithdrawalQueue::claimWithdrawalsToCall {
                    _requestIds: c._requestIds,
                    _hints: c._hints,
                    _recipient: ATTACKER,
                }
                .abi_encode()
                .into(),
            )
        },
        None,
    )
    .await?;
    assert_eq!(v.unwrap_err(), codes::RECIPIENT);
    Ok(())
}

#[tokio::test]
async fn a_claim_by_someone_who_doesnt_own_the_request_fails_simulation() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let v = tampered(&url, CLAIM, |_| None, Some(ATTACKER)).await?;
    assert_eq!(v.unwrap_err(), codes::SIMULATION_FAILED);
    Ok(())
}
