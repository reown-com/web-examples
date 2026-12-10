//! Fork tests: real Ethereum mainnet Rocket Pool transactions, replayed through the whole
//! pipeline on an anvil fork at the block before each one, at that block's time.
//!
//! `RPC_URL_1=<archive RPC> cargo test --test fork_rocketpool` (skipped without `RPC_URL_1`).
//!
//! One transaction per flow of stake.rocketpool.net, all after the Saturn upgrade (blocks
//! 26.4M-26.6M): deposit pool `deposit()`, rETH `burn`, swap router `swapTo` / `swapFrom`, and
//! the rETH approval to the swap router. The negative cases take a real transaction and change
//! one thing an attacker would.

mod common;

use {
    alloy::{
        primitives::{Address, B256, Bytes, U256, address, b256},
        providers::{Provider, ProviderBuilder},
        sol_types::SolCall,
    },
    app_signature_signers::{
        apps::rocketpool::{self, IRocketSwapRouter, NO_MIN_OUT, NOT_RECEIVED},
        engine::Engine,
        filters::blocklist::Blocklist,
        policy::codes,
        simulate::anvil::AnvilSimulator,
    },
    serde_json::Value,
    std::sync::Arc,
};

const DOMAIN: &str = "stake.rocketpool.net";
const ATTACKER: Address = address!("00000000000000000000000000000000DeaDBeef");

const DEPOSIT: B256 = b256!("bee7da254d29a4fe1175fdb1c70020483e73f67092d355db40c75bccdae22857");
const SWAP_TO: B256 = b256!("755acc6547d1ff4d7fd91897df4024a1972a1c3b2f0181186b5be2441f3a4612");
const SWAP_FROM: B256 = b256!("377c733e9ba186cd028a6e2a38f0d430f46664b1e0d82e61dbd5c5d6ee666ff6");
const APPROVE: B256 = b256!("a97692d35e096bf4ce84fbd77425a0ff670fb5b64400418e4526aa8a543c9aac");

/// Real mainnet transactions the policy signs.
const SIGNED: &[(&str, B256)] = &[
    // RocketDepositPool.deposit(), 1.05 ETH, block 26601406.
    ("deposit", DEPOSIT),
    // RocketDepositPool.deposit(), the 0.01 ETH minimum, block 26585632.
    (
        "minimum deposit",
        b256!("2251cf6b2340fa6379ee750f137d289b370cbbe2d264596cc5065843bcaee103"),
    ),
    // rETH.burn, 0.4 rETH, block 26422585. (Burns that rely on collateral added earlier in
    // their own block can't be replayed at the block before, so the ones picked here were
    // covered by the collateral already there.)
    (
        "burn rETH",
        b256!("5b5a1c6483503d681f496ecdd671cbed822c58f74b1838244234e24ad3a65b72"),
    ),
    // rETH.burn, 0.46 rETH, block 26411811.
    (
        "burn rETH 2",
        b256!("ae60aadbb77fa1de159e2803cbf37db06a081f163fa7ca5fe2a2280cbab21401"),
    ),
    // RocketSwapRouter.swapTo, block 26490695.
    ("swap ETH for rETH", SWAP_TO),
    // RocketSwapRouter.swapTo, block 26425680.
    (
        "swap ETH for rETH 2",
        b256!("94497e57b114784753f6da7526e5981464636d17428404a7f5f8a8ddc5491a03"),
    ),
    // rETH.approve(RocketSwapRouter), block 26416453, then the swapFrom below (26416456).
    ("approve the swap router", APPROVE),
    ("swap rETH for ETH", SWAP_FROM),
    // rETH.approve(RocketSwapRouter), block 26502695.
    (
        "approve the swap router 2",
        b256!("cb5786cf5f6f940df11d5923d672045e4f0e546712b27f24971cdf1cc46dd2a4"),
    ),
];

#[tokio::test]
async fn real_rocketpool_transactions_are_signed() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let policy = rocketpool::policy()?;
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
        policy: rocketpool::policy()?,
        simulator: Some(Arc::new(AnvilSimulator::pinned(1, url.to_owned(), block))),
        blocklist: Blocklist::default(),
        sign_connections: true,
    })
}

async fn tx_from(url: &str, hash: B256) -> anyhow::Result<Address> {
    let p = ProviderBuilder::new().connect_http(url.parse()?);
    let tx: Value = p
        .raw_request("eth_getTransactionByHash".into(), (hash,))
        .await?;
    Ok(tx["from"].as_str().unwrap().parse()?)
}

/// `hash`'s request, with `edit` applied to its JSON transaction, decided at its block.
async fn decide_edited(
    url: &str,
    hash: B256,
    edit: impl FnOnce(&mut Value),
) -> anyhow::Result<Result<(), String>> {
    let r = common::replay_of(url, 1, hash).await?;
    let mut req: Value = serde_json::from_str(&r.request_json)?;
    edit(&mut req["params"]["request"]["params"][0]);
    let verdict = engine_at(url, r.block - 1)
        .await?
        .decide(&req.to_string(), DOMAIN, r.timestamp)
        .await;
    Ok(verdict.map(|_| ()).map_err(|e| e.code.to_owned()))
}

#[tokio::test]
async fn the_same_deposit_from_an_empty_account_fails_simulation() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let verdict = decide_edited(&url, DEPOSIT, |tx| {
        tx["from"] = Value::String(format!("{ATTACKER:?}"));
    })
    .await?;
    assert_eq!(verdict.unwrap_err(), codes::SIMULATION_FAILED);
    Ok(())
}

#[tokio::test]
async fn an_approval_to_someone_else_is_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let verdict = decide_edited(&url, APPROVE, |tx| {
        let data: Bytes = tx["data"].as_str().unwrap().parse().unwrap();
        let mut d = data.to_vec();
        d[16..36].copy_from_slice(ATTACKER.as_slice());
        tx["data"] = Value::String(Bytes::from(d).to_string());
    })
    .await?;
    assert_eq!(verdict.unwrap_err(), codes::APPROVAL);
    Ok(())
}

fn edit_swap_to(tx: &mut Value, edit: impl FnOnce(&mut IRocketSwapRouter::swapToCall)) {
    let data: Bytes = tx["data"].as_str().unwrap().parse().unwrap();
    let mut c = IRocketSwapRouter::swapToCall::abi_decode(&data).unwrap();
    edit(&mut c);
    tx["data"] = Value::String(Bytes::from(c.abi_encode()).to_string());
}

#[tokio::test]
async fn a_swap_without_slippage_protection_is_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let verdict = decide_edited(&url, SWAP_TO, |tx| {
        edit_swap_to(tx, |c| c._minTokensOut = U256::ZERO)
    })
    .await?;
    assert_eq!(verdict.unwrap_err(), NO_MIN_OUT);
    Ok(())
}

#[tokio::test]
async fn a_swap_that_cant_meet_its_minimum_is_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    // The router reverts with `LessThanMinimum` before the policy's own check.
    let verdict = decide_edited(&url, SWAP_TO, |tx| {
        edit_swap_to(tx, |c| c._minTokensOut = U256::from(10).pow(U256::from(24)))
    })
    .await?;
    let code = verdict.unwrap_err();
    assert!(
        code == codes::SIMULATION_FAILED || code == NOT_RECEIVED,
        "{code}"
    );
    Ok(())
}

#[tokio::test]
async fn the_same_unstake_from_another_account_fails_simulation() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    // Statically identical, but this account holds no rETH and gave no allowance.
    let from = tx_from(&url, SWAP_FROM).await?;
    assert_ne!(from, ATTACKER);
    let verdict = decide_edited(&url, SWAP_FROM, |tx| {
        tx["from"] = Value::String(format!("{ATTACKER:?}"));
    })
    .await?;
    assert_eq!(verdict.unwrap_err(), codes::SIMULATION_FAILED);
    Ok(())
}
