//! Fork tests: real Ethereum mainnet Safe transactions, replayed through the whole pipeline on an
//! anvil fork at the block before each one, at that block's time.
//!
//! `RPC_URL_1=<archive RPC> cargo test --test fork_safe` (skipped without `RPC_URL_1`).
//!
//! The transactions were picked from blocks 26601224-26602508 and cover the shapes an owner's
//! wallet sends for Safe{Wallet}: Safe creation through the v1.4.1 and v1.5.0 factories (the v1.5.0
//! one carries Safe{Wallet}'s `paymentReceiver` ecosystem tag and SafeToL2Setup), and
//! `execTransaction` with a native transfer, ERC-20 transfers, and MultiSend / MultiSendCallOnly
//! batches of v1.3.0, v1.4.1 and v1.5.0. The negative cases take a real transaction and change
//! one thing an attacker would.

mod common;

use {
    alloy::{
        primitives::{Address, B256, Bytes, U256, address, b256},
        sol_types::SolCall,
    },
    app_signature_signers::{
        apps::safe::{self, abi::ISafe, envelope},
        engine::Engine,
        filters::blocklist::Blocklist,
        policy::codes,
        simulate::anvil::AnvilSimulator,
    },
    serde_json::Value,
    std::sync::Arc,
};

const DOMAIN: &str = "app.safe.global";
const ATTACKER: Address = address!("00000000000000000000000000000000DeaDBeef");

/// Real mainnet transactions the policy signs.
const SIGNED: &[(&str, B256)] = &[
    // SafeProxyFactory v1.5.0 createProxyWithNonce: 4 owners, threshold 3, SafeToL2Setup,
    // CompatibilityFallbackHandler v1.5.0, paymentReceiver = Safe{Wallet}'s ecosystem tag.
    (
        "create a v1.5.0 Safe (Safe{Wallet})",
        b256!("8e1591e33b0084242c0e7918c975de8025bd32dfe3aa5d22c20ab67ea6eb7264"),
    ),
    // SafeProxyFactory v1.4.1 createProxyWithNonce: 3 owners, threshold 2.
    (
        "create a v1.4.1 Safe",
        b256!("9bdce6ddbac94bf88835819a9f51415ba399f3e727c8c34868c17fb9a4a2dc6e"),
    ),
    // execTransaction: native transfer.
    (
        "send ETH",
        b256!("4f8bc5217440bd24cd88985e933fb652939c3882667db3abe276136d812abccd"),
    ),
    // execTransaction: USDT transfer.
    (
        "send USDT",
        b256!("3b91132b740dc6f2748e86a658f32857f16439f91be1b23db135213a9631a62b"),
    ),
    // execTransaction: USDC transfer.
    (
        "send USDC",
        b256!("1c069178f77eb09357957329414c7578c87b1611864148c65d61b7308315837f"),
    ),
    // execTransaction: delegatecall to MultiSendCallOnly v1.4.1.
    (
        "batch through MultiSendCallOnly v1.4.1",
        b256!("af0bf45f3bf6b283acbf978a4f3e4fe4219ec1c880c4ad8c5c74bebe9f8002ea"),
    ),
    // execTransaction: delegatecall to MultiSend v1.5.0.
    (
        "batch through MultiSend v1.5.0",
        b256!("01b6f829f82f65b4a3a7f535e9584b557ac3e73f148f50e045fc6e85bb03d7ab"),
    ),
    // execTransaction: delegatecall to MultiSendCallOnly v1.3.0.
    (
        "batch through MultiSendCallOnly v1.3.0",
        b256!("26fd7f199fee20756d2ac76a6210a63ca226f3c2d67807dfd09774d87f079998"),
    ),
];

#[tokio::test]
async fn real_safe_transactions_are_signed() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let policy = safe::policy()?;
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

/// The USDC transfer, with its `execTransaction` decoded so a test can change one thing.
async fn tampered(
    url: &str,
    edit: impl FnOnce(&mut ISafe::execTransactionCall),
) -> anyhow::Result<(common::Replay, String)> {
    let hash = b256!("1c069178f77eb09357957329414c7578c87b1611864148c65d61b7308315837f");
    let r = common::replay_of(url, 1, hash).await?;
    let mut req: Value = serde_json::from_str(&r.request_json)?;
    let tx = &mut req["params"]["request"]["params"][0];
    let data: Bytes = tx["data"].as_str().unwrap().parse()?;
    let mut call = ISafe::execTransactionCall::abi_decode(&data)?;
    edit(&mut call);
    tx["data"] = Value::String(Bytes::from(call.abi_encode()).to_string());
    let json = req.to_string();
    Ok((r, json))
}

async fn decide(url: &str, r: &common::Replay, json: &str) -> anyhow::Result<&'static str> {
    let engine = Engine {
        policy: safe::policy()?,
        simulator: Some(Arc::new(AnvilSimulator::pinned(
            1,
            url.to_owned(),
            r.block - 1,
        ))),
        blocklist: Blocklist::default(),
        sign_connections: true,
    };
    Ok(engine
        .decide(json, DOMAIN, r.timestamp)
        .await
        .err()
        .map(|e| e.code)
        .unwrap_or("signed"))
}

#[tokio::test]
async fn a_redirected_transfer_fails_the_owners_signatures() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    // Statically fine (a transfer from the Safe), but the owners signed another SafeTx hash:
    // the Safe reverts, so the simulation does.
    let (r, json) = tampered(&url, |c| {
        let mut t = app_signature_signers::abi::IERC20::transferCall::abi_decode(&c.data).unwrap();
        t.to = ATTACKER;
        c.data = t.abi_encode().into();
    })
    .await?;
    assert_eq!(decide(&url, &r, &json).await?, codes::SIMULATION_FAILED);
    Ok(())
}

#[tokio::test]
async fn a_delegatecall_to_a_stranger_is_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let (r, json) = tampered(&url, |c| {
        c.to = ATTACKER;
        c.operation = 1;
    })
    .await?;
    assert_eq!(decide(&url, &r, &json).await?, envelope::SAFE_DELEGATECALL);
    Ok(())
}

#[tokio::test]
async fn a_gas_refund_is_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let (r, json) = tampered(&url, |c| {
        c.gasPrice = U256::from(1);
        c.refundReceiver = ATTACKER;
    })
    .await?;
    assert_eq!(decide(&url, &r, &json).await?, envelope::SAFE_REFUND);
    Ok(())
}
