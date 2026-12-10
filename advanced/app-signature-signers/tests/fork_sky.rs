//! Fork tests: real Ethereum mainnet Sky transactions, replayed through the whole pipeline on
//! an anvil fork at the block before each one, at that block's time.
//!
//! `RPC_URL_1=<archive RPC> cargo test --test fork_sky` (skipped without `RPC_URL_1`).
//!
//! The transactions were picked from blocks 26594900-26602900 (conversion, savings, PSM, farm
//! and Staking Engine traffic). The negative cases take a real transaction and change one thing
//! an attacker would.

mod common;

use {
    alloy::{
        primitives::{Address, B256, Bytes, address, b256},
        sol_types::SolCall,
    },
    app_signature_signers::{
        apps::sky::{self, ILockstakeEngine, IUsdsPsmWrapper},
        engine::Engine,
        filters::blocklist::Blocklist,
        policy::codes,
        simulate::anvil::AnvilSimulator,
    },
    serde_json::Value,
    std::sync::Arc,
};

const DOMAIN: &str = "app.sky.money";
const ATTACKER: Address = address!("00000000000000000000000000000000DeaDBeef");
const SELL_GEM: B256 = b256!("1a40d85b66a22d3ab2378244235c71f0d3d793d8fbe77db9aee7a11001660db5");
const ENGINE_FREE: B256 = b256!("215142746585fbb15d1010d3ba1767a700d5e52c5b196fd3b83e2ebf05e97ce5");

/// Real mainnet transactions the policy signs.
const SIGNED: &[(&str, B256)] = &[
    (
        "DaiUsds.daiToUsds",
        b256!("17f9ec6ec82f88f9176e4d7a49afe5cc92be0f696acb8ddcb65ced59d1c7d73a"),
    ),
    (
        "MkrSky.mkrToSky",
        b256!("ef6fb8eb668e834f17d1d89b46a9ae169ea136373eb53e54ef2f484cf059da57"),
    ),
    (
        "sUSDS.deposit (referral)",
        b256!("d524b06878365c19da6c69a9abdc94afce18d4a3a88f26bceaa9855487e083a7"),
    ),
    (
        "sUSDS.withdraw",
        b256!("15419a9b3ef7ddf64f117a8668a44e48e032230efb72cdac48579749bffdf4e2"),
    ),
    ("PSM wrapper sellGem", SELL_GEM),
    (
        "PSM wrapper buyGem",
        b256!("cb985fe8b4fd30d38d786c03f27113aef0f5b4e9e6abc62aa1025987940e54ef"),
    ),
    (
        "farm stake (referral)",
        b256!("929789eac4fdf92689e34f98da640e473ee4df19e54549cc8af2ea02dd620d27"),
    ),
    (
        "farm withdraw",
        b256!("765d36fb7b2aacbb3020a1bd6a8cbb41cd1e8ae0010afb765d078066c8056bff"),
    ),
    (
        "farm getReward",
        b256!("7dc6dc905ce481e4ccee928ade2595416543980fba58bf83851f8a8f26167fc8"),
    ),
    (
        "farm exit",
        b256!("ab887f575739511e9a4672a2542195769d53fe974f5eca2d34736a7f3f758959"),
    ),
    (
        "Staking Engine lock",
        b256!("1ea23736860c852232acf4938de643e75fa8bc2e429b71c531dafbfbcbc82939"),
    ),
    ("Staking Engine free", ENGINE_FREE),
    (
        "Staking Engine wipe",
        b256!("92cb1bd41d84dd3fa7101ad7e96cdde0613cde581359627c2540d1305094a07c"),
    ),
    (
        "Staking Engine selectVoteDelegate",
        b256!("e30b315ff3f5c11ff3a2db14f9a1be7fdd42f9edc1bdee548b799412e144a466"),
    ),
    (
        "Staking Engine getReward",
        b256!("94aa903e5eac5e46f7b0da7bbb6677fb1492b96916cf18e8aa01821f50ed41d7"),
    ),
    (
        "Staking Engine multicall",
        b256!("3b1f97ae8ba122f60b534e7695a155f097bfbb2d3c92c0dbcf95ca332071bc37"),
    ),
    (
        "approve DAI to DaiUsds",
        b256!("2bbc1030be13e48e2615f8ef97bf418945295456b662357a82fb2cab6fe9b496"),
    ),
    (
        "approve SKY to the Staking Engine",
        b256!("3cf24f79f0e5eb9c6281f5383a13ea15f51df8f215edf226ebbac77a4c3e6435"),
    ),
    (
        "approve USDS to sUSDS",
        b256!("477d9d54cab079fae7e60178ee45a9aea9f8505e86b9ba9c70f34f0446da2a3c"),
    ),
];

#[tokio::test]
async fn real_sky_transactions_are_signed() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let policy = sky::policy()?;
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
        policy: sky::policy()?,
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
async fn a_psm_swap_to_someone_else_is_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let code = tampered(&url, SELL_GEM, |d| {
        let mut c = IUsdsPsmWrapper::sellGemCall::abi_decode(&d)?;
        c.usr = ATTACKER;
        Ok(c.abi_encode())
    })
    .await?;
    assert_eq!(code, codes::RECIPIENT);
    Ok(())
}

#[tokio::test]
async fn freeing_staked_sky_to_someone_else_is_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let code = tampered(&url, ENGINE_FREE, |d| {
        let mut c = ILockstakeEngine::freeCall::abi_decode(&d)?;
        c.to = ATTACKER;
        Ok(c.abi_encode())
    })
    .await?;
    assert_eq!(code, codes::RECIPIENT);
    Ok(())
}
