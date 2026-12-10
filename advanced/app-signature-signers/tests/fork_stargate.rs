//! Fork tests: real Ethereum mainnet Stargate V2 bridges, replayed through the whole pipeline on
//! an anvil fork at the block before each one, at that block's time.
//!
//! `RPC_URL_1=<archive RPC> cargo test --test fork_stargate` (skipped without `RPC_URL_1`).
//!
//! The transactions were picked from blocks 26592854-26600834, from every transaction a wallet
//! sent straight to Ethereum's USDC, USDT and native pools: all were taxi `send` / `sendToken`
//! without options; the rest came through aggregators with a compose message. No liquidity or
//! farming transaction was sent in that range; those flows are covered by the unit tests. The
//! negative cases take a real transaction and change one thing an attacker would.

mod common;

use {
    alloy::{
        primitives::{Address, B256, Bytes, U256, address, b256},
        sol_types::SolCall,
    },
    app_signature_signers::{
        apps::stargate::{self, IStargate},
        engine::Engine,
        filters::blocklist::Blocklist,
        policy::codes,
        simulate::anvil::AnvilSimulator,
    },
    serde_json::Value,
    std::sync::Arc,
};

const DOMAIN: &str = "stargate.finance";
const ATTACKER: Address = address!("00000000000000000000000000000000DeaDBeef");

/// Real mainnet transactions the policy signs.
const SIGNED: &[(&str, B256)] = &[
    // Native pool sendToken: 0.0014 ETH to Base.
    (
        "sendToken ETH to Base",
        b256!("90339cf69d3b5e8671bea81b273c71cf0702b7fb217d31ad72547e9a5f863253"),
    ),
    // Native pool send: 4.05 ETH to Berachain.
    (
        "send ETH to Berachain",
        b256!("cc69f258d376cfe91401d9dc584c28c524288e2b6963a67d43327063a8daaf3f"),
    ),
    // USDT pool send: 50,000 USDT to BNB.
    (
        "send USDT to BNB",
        b256!("d1404b7e1b8572872761500225d48c7982d624a52b99fb0cd26d2429b26ff069"),
    ),
    // USDT pool send: 200,000 USDT to BNB.
    (
        "send USDT to BNB (2)",
        b256!("17d9bc81739451846bb2c4e893e9af36969c078cb532ed2d35104105a99d8d60"),
    ),
    // USDC pool send: 499,995 USDC to Tempo.
    (
        "send USDC to Tempo",
        b256!("060c387d3afb231d8870f85e605cd894386c509366fc4d69015d02db4d5040ff"),
    ),
];

const USDT_SEND: B256 = b256!("d1404b7e1b8572872761500225d48c7982d624a52b99fb0cd26d2429b26ff069");

#[tokio::test]
async fn real_stargate_transactions_are_signed() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let policy = stargate::policy()?;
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

/// A real aggregator bridge: native pool send to Arbitrum, paid to the aggregator's contract with a
/// compose message for a destination swap.
#[tokio::test]
async fn a_real_compose_bridge_is_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let hash = b256!("e74e7f1013109b677cfc64ad3891cb4b44275f645aa35961af4b321a43eef281");
    let verdict = common::decide(stargate::policy()?, &url, 1, hash, DOMAIN).await?;
    assert_eq!(verdict.unwrap_err().code, codes::RECIPIENT);
    Ok(())
}

async fn engine_at(url: &str, block: u64) -> anyhow::Result<Engine> {
    Ok(Engine {
        policy: stargate::policy()?,
        simulator: Some(Arc::new(AnvilSimulator::pinned(1, url.to_owned(), block))),
        blocklist: Blocklist::default(),
        sign_connections: true,
    })
}

/// A real transaction with its calldata changed by `edit`, and the verdict.
async fn tampered(
    url: &str,
    hash: B256,
    edit: impl FnOnce(&mut IStargate::sendCall),
) -> anyhow::Result<&'static str> {
    let r = common::replay_of(url, 1, hash).await?;
    let mut req: Value = serde_json::from_str(&r.request_json)?;
    let tx = &mut req["params"]["request"]["params"][0];
    let data: Bytes = tx["data"].as_str().unwrap().parse()?;
    let mut c = IStargate::sendCall::abi_decode(&data)?;
    edit(&mut c);
    tx["data"] = Value::String(Bytes::from(c.abi_encode()).to_string());
    let verdict = engine_at(url, r.block - 1)
        .await?
        .decide(&req.to_string(), DOMAIN, r.timestamp)
        .await;
    Ok(verdict.err().map(|e| e.code).unwrap_or("signed"))
}

#[tokio::test]
async fn a_send_to_someone_else_is_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    assert_eq!(
        tampered(&url, USDT_SEND, |c| c.sendParam.to = ATTACKER.into_word()).await?,
        codes::RECIPIENT
    );
    assert_eq!(
        tampered(&url, USDT_SEND, |c| c.refundAddress = ATTACKER).await?,
        codes::RECIPIENT
    );
    Ok(())
}

#[tokio::test]
async fn a_send_with_a_compose_message_is_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let code = tampered(&url, USDT_SEND, |c| {
        c.sendParam.composeMsg = Bytes::from(vec![1; 64])
    })
    .await?;
    assert_eq!(code, "stargate_compose");
    Ok(())
}

#[tokio::test]
async fn a_send_that_accepts_a_big_loss_is_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let code = tampered(&url, USDT_SEND, |c| {
        c.sendParam.minAmountLD = c.sendParam.amountLD / U256::from(2)
    })
    .await?;
    assert_eq!(code, "stargate_fee_too_high");
    Ok(())
}

#[tokio::test]
async fn a_send_whose_minimum_cant_be_met_fails_simulation() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    // Stargate charges a fee: asking for the full amount on arrival makes the pool revert.
    let code = tampered(&url, USDT_SEND, |c| {
        c.sendParam.minAmountLD = c.sendParam.amountLD
    })
    .await?;
    assert_eq!(code, codes::SIMULATION_FAILED);
    Ok(())
}
