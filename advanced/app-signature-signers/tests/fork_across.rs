//! Fork tests: real Ethereum mainnet Across deposits, replayed through the whole pipeline on an
//! anvil fork at the block before each one, at that block's time.
//!
//! `RPC_URL_1=<archive RPC> cargo test --test fork_across` (skipped without `RPC_URL_1`).
//!
//! The transactions were picked from blocks 26599771-26599820, from every `FundsDeposited` on
//! the Ethereum SpokePool whose transaction the depositor sent to the SpokePool or the
//! SpokePoolPeriphery: plain ERC-20 and native deposits, and swap-and-bridge through the
//! Universal Router and LI.FI, one of them paying the destination MulticallHandler with a
//! drain-to-you message. Gasless deposits (EIP-712) can't be replayed: a relayer submits them.
//! The negative cases take a real transaction and change one thing an attacker would.

mod common;

use {
    alloy::{
        primitives::{Address, B256, Bytes, U256, address, b256},
        sol_types::SolCall,
    },
    app_signature_signers::{
        apps::across::{self, deposit::ISpokePool, periphery::ISpokePoolPeriphery},
        engine::Engine,
        filters::blocklist::Blocklist,
        policy::codes,
        simulate::anvil::AnvilSimulator,
    },
    serde_json::Value,
    std::sync::Arc,
};

const DOMAIN: &str = "app.across.to";
const ATTACKER: Address = address!("00000000000000000000000000000000DeaDBeef");

/// Real mainnet transactions the policy signs.
const SIGNED: &[(&str, B256)] = &[
    // SpokePool.depositV3: 99.99 USDC to Base, with the interface's integrator tag.
    (
        "depositV3 USDC to Base",
        b256!("7cc35c933c500d78ac43ce6aeefc760d3d78b6f7176a343372d361b9215b2579"),
    ),
    // SpokePool.depositV3 with value: 0.001 ETH to Base.
    (
        "depositV3 ETH to Base",
        b256!("e1012e8f90bb13177e4f0c9b4577138384436dee3837e6a41c1d4105e8b60b89"),
    ),
    // SpokePool.depositV3 with value: 0.17 ETH to Robinhood chain.
    (
        "depositV3 ETH to Robinhood",
        b256!("18fa556d9b6fb2b627c596414170510f66680bd466db1429aaf0c13dbf8cb82a"),
    ),
    // Periphery.swapAndBridge: USDC -> USDT on the Universal Router, to BNB's USDT through the
    // MulticallHandler (drain to the depositor), with an exclusive relayer.
    (
        "swapAndBridge via Universal Router to BNB",
        b256!("7558c25437467f2abdc69164326db16ce89981bdcecd8661bdd7d26bad527450"),
    ),
    // Periphery.swapAndBridge with value: ETH -> USDC through LI.FI, to Base.
    (
        "swapAndBridge via LI.FI to Base",
        b256!("379cf09b507d478f217a66eb83a46783d0588359ebb484ff1a817d7b9dc7425f"),
    ),
];

const USDC_DEPOSIT: B256 =
    b256!("7cc35c933c500d78ac43ce6aeefc760d3d78b6f7176a343372d361b9215b2579");
const SWAP_AND_BRIDGE: B256 =
    b256!("7558c25437467f2abdc69164326db16ce89981bdcecd8661bdd7d26bad527450");

#[tokio::test]
async fn real_across_transactions_are_signed() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let policy = across::policy()?;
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

/// A real deposit to a recipient other than the depositor: the interface allows it, the policy
/// doesn't (`guarantees/across.md`).
#[tokio::test]
async fn a_real_deposit_to_another_address_is_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let hash = b256!("8bce0b2899a51143dd5d14872f1bc0df6db5fea13258f0f7cc1394699dafad11");
    let verdict = common::decide(across::policy()?, &url, 1, hash, DOMAIN).await?;
    assert_eq!(verdict.unwrap_err().code, codes::RECIPIENT);
    Ok(())
}

async fn engine_at(url: &str, block: u64) -> anyhow::Result<Engine> {
    Ok(Engine {
        policy: across::policy()?,
        simulator: Some(Arc::new(AnvilSimulator::pinned(1, url.to_owned(), block))),
        blocklist: Blocklist::default(),
        sign_connections: true,
    })
}

/// A real transaction with its calldata changed by `edit`, and the verdict.
async fn tampered(
    url: &str,
    hash: B256,
    edit: impl FnOnce(&[u8]) -> Vec<u8>,
) -> anyhow::Result<&'static str> {
    let r = common::replay_of(url, 1, hash).await?;
    let mut req: Value = serde_json::from_str(&r.request_json)?;
    let tx = &mut req["params"]["request"]["params"][0];
    let data: Bytes = tx["data"].as_str().unwrap().parse()?;
    tx["data"] = Value::String(Bytes::from(edit(&data)).to_string());
    let verdict = engine_at(url, r.block - 1)
        .await?
        .decide(&req.to_string(), DOMAIN, r.timestamp)
        .await;
    Ok(verdict.err().map(|e| e.code).unwrap_or("signed"))
}

fn edit_deposit(data: &[u8], f: impl FnOnce(&mut ISpokePool::depositV3Call)) -> Vec<u8> {
    let mut c = ISpokePool::depositV3Call::abi_decode(data).unwrap();
    f(&mut c);
    c.abi_encode()
}

#[tokio::test]
async fn a_deposit_paid_to_someone_else_is_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let code = tampered(&url, USDC_DEPOSIT, |d| {
        edit_deposit(d, |c| c.recipient = ATTACKER)
    })
    .await?;
    assert_eq!(code, codes::RECIPIENT);
    Ok(())
}

#[tokio::test]
async fn a_deposit_that_gives_away_the_output_is_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    // Half the input as output: the rest would go to whichever relayer fills it.
    let code = tampered(&url, USDC_DEPOSIT, |d| {
        edit_deposit(d, |c| c.outputAmount = c.inputAmount / U256::from(2))
    })
    .await?;
    assert_eq!(code, "across_fee_too_high");
    Ok(())
}

#[tokio::test]
async fn a_deposit_to_an_unserved_chain_is_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let code = tampered(&url, USDC_DEPOSIT, |d| {
        edit_deposit(d, |c| c.destinationChainId = U256::from(424242))
    })
    .await?;
    assert_eq!(code, codes::CROSS_CHAIN);
    Ok(())
}

#[tokio::test]
async fn a_swap_and_bridge_whose_swap_falls_short_fails_simulation() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    // The minimum raised past what the swap returns (the output raised with it, so the static
    // fee check still passes): the periphery reverts.
    let code = tampered(&url, SWAP_AND_BRIDGE, |d| {
        let mut c = ISpokePoolPeriphery::swapAndBridgeCall::abi_decode(d).unwrap();
        let s = &mut c.swapAndDepositData;
        s.minExpectedInputTokenAmount *= U256::from(2);
        s.depositData.outputAmount *= U256::from(2);
        c.abi_encode()
    })
    .await?;
    assert_eq!(code, codes::SIMULATION_FAILED);
    Ok(())
}

#[tokio::test]
async fn a_swap_and_bridge_through_an_unknown_exchange_is_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let code = tampered(&url, SWAP_AND_BRIDGE, |d| {
        let mut c = ISpokePoolPeriphery::swapAndBridgeCall::abi_decode(d).unwrap();
        c.swapAndDepositData.exchange = ATTACKER;
        c.abi_encode()
    })
    .await?;
    assert_eq!(code, "across_exchange_not_allowed");
    Ok(())
}
