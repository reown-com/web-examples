//! Fork tests: real Ethereum mainnet OpenSea transactions, replayed through the whole pipeline
//! on an anvil fork at the block before each one, at that block's time.
//!
//! `RPC_URL_1=<archive RPC> cargo test --test fork_opensea` (skipped without `RPC_URL_1`).
//!
//! The transactions were picked from blocks 26602706-26602738 among calls to Seaport 1.6 whose
//! calldata ends with OpenSea's domain tag (`0x3d958fe2`, appended by opensea.io). They cover
//! the shapes opensea.io sends: a basic-order purchase, an advanced purchase with creator fees, a
//! sweep, accepting a collection offer (criteria resolver), accepting an offer through
//! `matchAdvancedOrders` with a counter-listing, and a cancel. The negative cases take a real
//! transaction and change one thing an attacker would.

mod common;

use {
    alloy::{
        primitives::{Address, B256, Bytes, address, b256},
        sol_types::SolCall,
    },
    app_signature_signers::{
        apps::opensea::{self, seaport::ISeaport},
        engine::Engine,
        filters::blocklist::Blocklist,
        simulate::anvil::AnvilSimulator,
    },
    serde_json::Value,
    std::sync::Arc,
};

const DOMAIN: &str = "opensea.io";
const ATTACKER: Address = address!("00000000000000000000000000000000DeaDBeef");

const SIGNED: &[(&str, B256)] = &[
    (
        "basic order purchase",
        b256!("bb1e9effd29f7f869992b49efe3354166e663dce9a2726c2e3c10c9201080d22"),
    ),
    (
        "advanced purchase with creator fee",
        b256!("cb83777ee8bff3c9f6ccc83c1dad37d80d1b0b2afb0cf404939c9be370d12714"),
    ),
    (
        "sweep of two listings",
        b256!("61ccb1fbea7c1c659b356bd05f4ff71f11cde91846d8ac1eaedb52a031412796"),
    ),
    (
        "accept a collection offer",
        b256!("c7df2a6f7e8bb1bb3c7b4dbcb581f6616116809308c71eb6106a677bb36e51c0"),
    ),
    (
        "accept an offer by match",
        b256!("21ae7e8c133980467ad08fa39a6407ab85a352c18f01f6c6b875dcaf9c880cda"),
    ),
    (
        "cancel a listing",
        b256!("2a6b882a87d07d5e9a4773a43104e09ad619b993cbb571fc4e9fecc1d8115d56"),
    ),
];

#[tokio::test]
async fn real_opensea_transactions_are_signed() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let policy = opensea::policy()?;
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
        policy: opensea::policy()?,
        simulator: Some(Arc::new(AnvilSimulator::pinned(1, url.to_owned(), block))),
        blocklist: Blocklist::default(),
        sign_connections: true,
    })
}

#[tokio::test]
async fn a_purchase_delivered_to_someone_else_is_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let hash = b256!("cb83777ee8bff3c9f6ccc83c1dad37d80d1b0b2afb0cf404939c9be370d12714");
    let r = common::replay_of(&url, 1, hash).await?;
    let mut req: Value = serde_json::from_str(&r.request_json)?;
    let tx = &mut req["params"]["request"]["params"][0];
    let data: Bytes = tx["data"].as_str().unwrap().parse()?;
    let mut call = ISeaport::fulfillAdvancedOrderCall::abi_decode(&data)?;
    call.recipient = ATTACKER;
    tx["data"] = Value::String(Bytes::from(call.abi_encode()).to_string());
    let verdict = engine_at(&url, r.block - 1)
        .await?
        .decide(&req.to_string(), DOMAIN, r.timestamp)
        .await;
    assert_eq!(verdict.unwrap_err().code, "recipient_not_allowed");
    Ok(())
}

#[tokio::test]
async fn an_offer_accepted_into_someone_elses_counter_listing_is_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    // The same accept-offer match, sent by another account: the counter-listing and the match
    // recipient are the original seller's, not the sender's.
    let hash = b256!("21ae7e8c133980467ad08fa39a6407ab85a352c18f01f6c6b875dcaf9c880cda");
    let r = common::replay_of(&url, 1, hash).await?;
    let mut req: Value = serde_json::from_str(&r.request_json)?;
    req["params"]["request"]["params"][0]["from"] = Value::String(format!("{ATTACKER:?}"));
    let verdict = engine_at(&url, r.block - 1)
        .await?
        .decide(&req.to_string(), DOMAIN, r.timestamp)
        .await;
    assert_eq!(verdict.unwrap_err().code, "recipient_not_allowed");
    Ok(())
}
