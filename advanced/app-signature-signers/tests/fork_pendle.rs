//! Fork tests: real Ethereum mainnet Pendle Router V4 transactions, replayed through the whole
//! pipeline on an anvil fork at the block before each one, at that block's time.
//!
//! `RPC_URL_1=<archive RPC> cargo test --test fork_pendle` (skipped without `RPC_URL_1`).
//!
//! The transactions were picked from about 150 router transactions in blocks 26594000-26600900,
//! one or more per function and per aggregator route the interface used in that range. Limit
//! orders (EIP-712) can't be replayed: makers only sign them. The negative cases take a real
//! transaction and change one thing an attacker would.

mod common;

use {
    alloy::{
        primitives::{Address, B256, Bytes, U256, address, b256},
        sol_types::SolCall,
    },
    app_signature_signers::{
        apps::pendle::{
            self,
            swap::{IKyber, IPendleRouter},
        },
        engine::Engine,
        filters::blocklist::Blocklist,
        policy::codes,
        simulate::anvil::AnvilSimulator,
    },
    serde_json::Value,
    std::sync::Arc,
};

const DOMAIN: &str = "app.pendle.finance";
const ATTACKER: Address = address!("00000000000000000000000000000000DeaDBeef");

/// Real mainnet transactions the policy signs.
const SIGNED: &[(&str, B256)] = &[
    (
        "swapExactTokenForPt, no aggregator",
        b256!("00899d988ccb76d13815209e13162bb4653c8cb4d4076d7f6c2bbb25d14a65eb"),
    ),
    (
        "swapExactTokenForPt via KyberSwap",
        b256!("0aebd7366f68d4d88e262d71693f8a5855f4b4aa5f13e1b5ced5cb39b78d4543"),
    ),
    (
        "swapExactTokenForPt via 0x",
        b256!("04d55084126c8fb0aa5d728e6686a31deabec6d748665727cea3b21f124bc29c"),
    ),
    (
        "swapExactTokenForYt via 0x",
        b256!("0293ffeac82ca679d64c20ec2cb310ee28da2e0241ad195886633bf6ac1b8cdb"),
    ),
    (
        "swapExactPtForToken",
        b256!("15d0f219738a3fa4e6c44e52f7485a7a1ae228a24f4466efca9109b15cfc86b3"),
    ),
    (
        "swapExactPtForToken with limit-order fills",
        b256!("08fbcc41f95f6b838a78c1bc5ab589b6730b976bac32caeda9783e976ee38867"),
    ),
    (
        "swapExactYtForToken via 0x",
        b256!("1381217089effb07dad8393e43e32cc4f482640622b93f79ebd4ec2be32f0505"),
    ),
    (
        "addLiquiditySingleToken",
        b256!("08ee92df0a131fc318e3a5aeb940c94a9c9385f135d5c0a0cb619e7a3f9873e7"),
    ),
    (
        "addLiquiditySingleToken via KyberSwap",
        b256!("0ff3f26a039fc9145d2d41488eb486be075e7b4479d070c96edbf31ecd69fb7d"),
    ),
    (
        "mintPyFromToken",
        b256!("0a10d57c1d516f058cbf566b867a68a5c02b9c82b4841913eabfa8e29d365be5"),
    ),
    (
        "redeemPyToToken",
        b256!("04e6f3ed15fb420eb8dd09d59c10773152ca2ec436e53cfe11dc8fc060d86e52"),
    ),
    (
        "redeemSyToToken",
        b256!("0cc59d41d1503ffecd2de6fa2e8a269012716324ab4f0d9eac0e11bfb0d8255f"),
    ),
    (
        "exitPostExpToToken",
        b256!("0218ea50603df0571964b72a45684a6753e5e3d678ca158f173a2b450bacd1ff"),
    ),
    (
        "exitPostExpToToken via KyberSwap",
        b256!("108cc826b188e8eee6ca76121a10361f93e3bd65ccaaeed3cc0db6f4170f114c"),
    ),
    (
        "multicall: exitPostExpToToken + claim",
        b256!("01d53db55ccf78afd2c4b7ecf27758571ae98febb1944d24cc5f62e911332950"),
    ),
    (
        "callAndReflect: redeem PT/YT, buy PT in another market",
        b256!("02ec44a72a09a4ffe1898dd41ca4f868f97f75e2b321d7675ed10e3d63d5ec22"),
    ),
    (
        "callAndReflect: sell YT, buy YT in another market",
        b256!("031563e1b034504b638cbe9bc58e7fe65706c9fe5bb4a7f29ac11f91f88ebe6e"),
    ),
    (
        "callAndReflect: remove liquidity + claim, add elsewhere",
        b256!("05519fa93b5f33bc61141437ba6edda6a74f5f7bef5504c02433eefa7b2940d8"),
    ),
];

const BUY_PT: B256 = b256!("00899d988ccb76d13815209e13162bb4653c8cb4d4076d7f6c2bbb25d14a65eb");
const BUY_PT_KYBER: B256 =
    b256!("0aebd7366f68d4d88e262d71693f8a5855f4b4aa5f13e1b5ced5cb39b78d4543");

#[tokio::test]
async fn real_pendle_transactions_are_signed() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let policy = pendle::policy()?;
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

/// Real interface routes the policy refuses, and why (`guarantees/pendle.md`).
#[tokio::test]
async fn real_routes_the_policy_cant_check_are_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let policy = pendle::policy()?;
    // An OKX route: its calldata is rescaled on-chain by a helper and isn't decoded.
    let okx = b256!("01eff364992f609427102326a3633e51deabf818a25a19b1c730bc358a40e923");
    let verdict = common::decide(policy.clone(), &url, 1, okx, DOMAIN).await?;
    assert_eq!(verdict.unwrap_err().code, "pendle_aggregator");
    // A KyberSwap route that pays part of the output to an address outside the swap.
    let skim = b256!("027aceaa286b196790ce5eafd41e236a7d5499512557d2d78f209314dd0d2ca6");
    let verdict = common::decide(policy, &url, 1, skim, DOMAIN).await?;
    assert_eq!(verdict.unwrap_err().code, codes::UNEXPECTED_FLOW);
    Ok(())
}

async fn engine_at(url: &str, block: u64) -> anyhow::Result<Engine> {
    Ok(Engine {
        policy: pendle::policy()?,
        simulator: Some(Arc::new(AnvilSimulator::pinned(1, url.to_owned(), block))),
        blocklist: Blocklist::default(),
        sign_connections: true,
    })
}

/// A real `swapExactTokenForPt` with its calldata changed by `edit`, and the verdict.
async fn tampered(
    url: &str,
    hash: B256,
    edit: impl FnOnce(&mut IPendleRouter::swapExactTokenForPtCall),
) -> anyhow::Result<&'static str> {
    let r = common::replay_of(url, 1, hash).await?;
    let mut req: Value = serde_json::from_str(&r.request_json)?;
    let tx = &mut req["params"]["request"]["params"][0];
    let data: Bytes = tx["data"].as_str().unwrap().parse()?;
    let mut c = IPendleRouter::swapExactTokenForPtCall::abi_decode(&data)?;
    edit(&mut c);
    tx["data"] = Value::String(Bytes::from(c.abi_encode()).to_string());
    let verdict = engine_at(url, r.block - 1)
        .await?
        .decide(&req.to_string(), DOMAIN, r.timestamp)
        .await;
    Ok(verdict.err().map(|e| e.code).unwrap_or("signed"))
}

#[tokio::test]
async fn a_swap_paid_to_someone_else_is_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    assert_eq!(
        tampered(&url, BUY_PT, |c| c.receiver = ATTACKER).await?,
        codes::RECIPIENT
    );
    Ok(())
}

#[tokio::test]
async fn an_unlisted_market_is_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    assert_eq!(
        tampered(&url, BUY_PT, |c| c.market = ATTACKER).await?,
        "pendle_unknown_market"
    );
    Ok(())
}

#[tokio::test]
async fn an_unreachable_minimum_fails_simulation() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let code = tampered(&url, BUY_PT, |c| c.minPtOut *= U256::from(1000)).await?;
    assert_eq!(code, codes::SIMULATION_FAILED);
    Ok(())
}

#[tokio::test]
async fn an_aggregator_route_paying_someone_else_is_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let code = tampered(&url, BUY_PT_KYBER, |c| {
        let mut k = IKyber::swapCall::abi_decode(&c.input.swapData.extCalldata).unwrap();
        k.execution.desc.dstReceiver = ATTACKER;
        c.input.swapData.extCalldata = k.abi_encode().into();
    })
    .await?;
    assert_eq!(code, codes::RECIPIENT);
    Ok(())
}
