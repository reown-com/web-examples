//! Fork tests: real Ethereum mainnet Spark transactions, replayed through the whole pipeline on
//! an anvil fork at the block before each one, at that block's time.
//!
//! `RPC_URL_1=<archive RPC> cargo test --test fork_spark` (skipped without `RPC_URL_1`).
//!
//! The transactions were picked from blocks 26583000-26602900 (SparkLend, savings vaults and
//! stSPK traffic). The negative cases take a real transaction and change one thing an attacker
//! would.

mod common;

use {
    alloy::{
        primitives::{Address, B256, Bytes, address, b256},
        sol_types::SolCall,
    },
    app_signature_signers::{
        apps::{aave::pool::IPool, sky::savings::ISavingsReferral, spark},
        engine::Engine,
        filters::blocklist::Blocklist,
        policy::codes,
        simulate::anvil::AnvilSimulator,
    },
    serde_json::Value,
    std::sync::Arc,
};

const DOMAIN: &str = "app.spark.fi";
const ATTACKER: Address = address!("00000000000000000000000000000000DeaDBeef");
const LEND_SUPPLY: B256 = b256!("af770a1805d8ad6dfc53cd4c5a9345e167287bf6514b67ab33dc25379e5b7f23");
const SPUSDC_DEPOSIT: B256 =
    b256!("532441d52a5eaee33f431ce76bb547be43b002bc5aefb2072280120a62f908ad");

/// Real mainnet transactions the policy signs.
const SIGNED: &[(&str, B256)] = &[
    ("SparkLend supply", LEND_SUPPLY),
    (
        "SparkLend supply (referral 128)",
        b256!("68f0eaa4f57eacbdff7735c95f27f4f7f6250a8ffa7bdfb049816696edefa1bd"),
    ),
    (
        "SparkLend supplyWithPermit",
        b256!("d3cddf05d8893ebe2ac5a239be13086a69b809eb58f1f648b5726e9684329063"),
    ),
    (
        "SparkLend borrow (referral 128)",
        b256!("1423146b16708dbe56758b86911e96bd1f912d7f2ff8ff420537f9c85f1b4378"),
    ),
    (
        "SparkLend gateway withdrawETH",
        b256!("057d425219076aedb85472214d53bb1bc7a9c0aeac9a003f67d073ff142d2526"),
    ),
    ("spUSDC deposit (referral)", SPUSDC_DEPOSIT),
    (
        "spUSDC redeem",
        b256!("5e38ec13c894651569b8dfe7ac8b117a019b2835a1922c32676b9fe2e6e43c25"),
    ),
    (
        "spUSDC withdraw",
        b256!("1234d2a0e7bcd8b1b078922222b0f817dbc0e791949ae873ab4e0f7f4a770ce5"),
    ),
    (
        "spUSDT deposit (referral)",
        b256!("dbad3ccb803ae7feddee37768d296c30ccafd7b3472e229cffe0748717ed68e1"),
    ),
    (
        "spUSDT withdraw",
        b256!("31eed9b74507a65158c3f717e3a672daee7a8440c4ccf0cff6e815f6615c772a"),
    ),
    (
        "spETH redeem",
        b256!("b7bc98d9469954affb21bebb3248da70ba6a104925653f4c8995117abd94261a"),
    ),
    (
        "sDAI redeem",
        b256!("2c2fde0b1abe6b91a02a3a4d89af7f006fb5c80a95bdd8229dbcb8b6c7fdc539"),
    ),
    (
        "stSPK deposit",
        b256!("0f3cfa8f782cb257a80c1edb97b5887f74a4ee048bba63a5c33f25d0ed2f9f63"),
    ),
    (
        "stSPK withdraw",
        b256!("2e1870b77686470540956418c6b392a64513b2af7545d89698f58670433e3980"),
    ),
    (
        "stSPK redeem",
        b256!("9eb09707d6996b5b38fdb2268e0aa95eac86ceb7e2eefc28d2de4274adb8f1fc"),
    ),
    (
        "approve cbBTC to the Pool",
        b256!("fd9673c0662c9314af89321db2ba4cdbfc8e80f4ef42f0a2dcd5f4587e9e6aba"),
    ),
    (
        "approve spWETH to the gateway",
        b256!("1276216b83ba33800f10e79a6f56bbf96bf86ed5f97773641b05625bf7fc71cb"),
    ),
    (
        "approve USDT to spUSDT",
        b256!("93105dad221f2adfa4213b92b1dae88217613c4923351f906bb95dee5555720e"),
    ),
];

#[tokio::test]
async fn real_spark_transactions_are_signed() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let policy = spark::policy()?;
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

async fn tampered(
    url: &str,
    hash: B256,
    edit: impl FnOnce(Bytes) -> anyhow::Result<Vec<u8>>,
) -> anyhow::Result<&'static str> {
    let r = common::replay_of(url, 1, hash).await?;
    let mut req: Value = serde_json::from_str(&r.request_json)?;
    let tx = &mut req["params"]["request"]["params"][0];
    let data: Bytes = tx["data"].as_str().unwrap().parse()?;
    tx["data"] = Value::String(Bytes::from(edit(data)?).to_string());
    let engine = Engine {
        policy: spark::policy()?,
        simulator: Some(Arc::new(AnvilSimulator::pinned(
            1,
            url.to_owned(),
            r.block - 1,
        ))),
        blocklist: Blocklist::default(),
        sign_connections: true,
    };
    Ok(engine
        .decide(&req.to_string(), DOMAIN, r.timestamp)
        .await
        .unwrap_err()
        .code)
}

#[tokio::test]
async fn a_sparklend_supply_credited_to_someone_else_is_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let code = tampered(&url, LEND_SUPPLY, |d| {
        let mut c = IPool::supplyCall::abi_decode(&d)?;
        c.onBehalfOf = ATTACKER;
        Ok(c.abi_encode())
    })
    .await?;
    assert_eq!(code, codes::RECIPIENT);
    Ok(())
}

#[tokio::test]
async fn a_savings_deposit_to_someone_else_is_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let code = tampered(&url, SPUSDC_DEPOSIT, |d| {
        let mut c = ISavingsReferral::depositCall::abi_decode(&d)?;
        c.receiver = ATTACKER;
        Ok(c.abi_encode())
    })
    .await?;
    assert_eq!(code, codes::RECIPIENT);
    Ok(())
}
