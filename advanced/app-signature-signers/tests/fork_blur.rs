//! Fork tests: real Ethereum mainnet Blur transactions, replayed through the whole pipeline on an
//! anvil fork at the block before each one, at that block's time.
//!
//! `RPC_URL_1=<archive RPC> cargo test --test fork_blur` (skipped without `RPC_URL_1`).
//!
//! blur.io closed on 2026-11-12, so the default policy signs exits only: the transactions are
//! BlurPool withdrawals, Blend repayments, lender auctions and seizures, and V2 cancels sent
//! after (or right before) the shutdown. The trading-mode cases replay real V2 purchases from
//! the last day of the frontend.

mod common;

use {
    alloy::primitives::{B256, b256},
    app_signature_signers::{
        apps::{
            blur::{self, Blur},
            opensea::pricing::PriceRules,
        },
        engine::Engine,
        filters::blocklist::Blocklist,
        simulate::anvil::AnvilSimulator,
    },
    serde_json::Value,
    std::sync::Arc,
};

const DOMAIN: &str = "blur.io";

const SIGNED: &[(&str, B256)] = &[
    (
        "BlurPool withdraw",
        b256!("a4a59e028b96be915e3b18a68c5e91186b9a9fb26cf9f10da3a37fe3bc8cb77c"),
    ),
    (
        "Blend repay",
        b256!("ce4c76ac5782ba1cf215302b9b579b9ead17009dd782e1836775a7a4331b696b"),
    ),
    (
        "Blend seize",
        b256!("50c46a31c31220def7895748a23593ac2ae147327a41d167224a98d4aea84a74"),
    ),
    (
        "Blend startAuction",
        b256!("90ac903a9c35195384fbd4da5fa61c1fb41c08c939d829ec094e658bcb63cb97"),
    ),
    (
        "V2 cancelTrades",
        b256!("5c063caff02c8ca70f6c9aa4bff034a35263e41a8572bde1069991de633cedc8"),
    ),
    (
        "V2 incrementNonce",
        b256!("5af5210a274d7a2bba0f5c8a7ba2da285a3e40131fef1aa6c5d535ed288a3747"),
    ),
];

const TRADES: &[(&str, B256)] = &[
    (
        "BlurPool deposit",
        b256!("0850bcf36643f89e55ea9ed43fdb387d16e5bf686c67ebd80a979e01683043ff"),
    ),
    (
        "V2 takeAskSingle",
        b256!("d7164c21b76fb35757e610f261e57fc20048556e11ffaf059f62fdb75b35ad86"),
    ),
    (
        "V2 takeAskSinglePool",
        b256!("ace4f87fdc8fb0630f6b861b7b78c39c71f8048cd6ba54f00b1737245294bede"),
    ),
];

#[tokio::test]
async fn real_blur_exits_are_signed() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let policy = blur::policy()?;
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

#[tokio::test]
async fn real_trades_are_refused_by_default_and_signed_in_trading_mode() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let closed = blur::policy()?;
    let trading: Arc<dyn app_signature_signers::policy::AppPolicy> = Arc::new(Blur {
        trading: true,
        prices: PriceRules::from_env("BLUR", blur::PRICE_CODES, Default::default(), 50)?,
    });
    for (name, hash) in TRADES {
        let verdict = common::decide(closed.clone(), &url, 1, *hash, DOMAIN).await?;
        assert_eq!(verdict.unwrap_err().code, "blur_trading_closed", "{name}");
        let verdict = common::decide(trading.clone(), &url, 1, *hash, DOMAIN).await?;
        assert!(
            verdict.is_ok(),
            "{name} ({hash}) was refused in trading mode: {:?}",
            verdict.err()
        );
    }
    Ok(())
}

#[tokio::test]
async fn repaying_someone_elses_loan_is_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let hash = b256!("ce4c76ac5782ba1cf215302b9b579b9ead17009dd782e1836775a7a4331b696b");
    let r = common::replay_of(&url, 1, hash).await?;
    let mut req: Value = serde_json::from_str(&r.request_json)?;
    req["params"]["request"]["params"][0]["from"] =
        Value::String("0x00000000000000000000000000000000deadbeef".into());
    let engine = Engine {
        policy: blur::policy()?,
        simulator: Some(Arc::new(AnvilSimulator::pinned(
            1,
            url.clone(),
            r.block - 1,
        ))),
        blocklist: Blocklist::default(),
        sign_connections: true,
    };
    let verdict = engine.decide(&req.to_string(), DOMAIN, r.timestamp).await;
    assert_eq!(verdict.unwrap_err().code, "recipient_not_allowed");
    Ok(())
}
