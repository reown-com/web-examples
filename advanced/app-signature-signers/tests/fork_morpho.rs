//! Fork tests: real Ethereum mainnet Morpho transactions, replayed through the whole pipeline
//! on an anvil fork at the block before each one, at that block's time.
//!
//! `RPC_URL_1=<archive RPC> cargo test --test fork_morpho` (skipped without `RPC_URL_1`).
//!
//! The transactions were picked from blocks 26584000-26602800 (Bundles, Morpho Blue and approval
//! traffic). The negative cases take a real transaction and change one thing an attacker would.

mod common;

use {
    alloy::{
        primitives::{Address, B256, Bytes, U256, address, b256},
        sol_types::SolCall,
    },
    app_signature_signers::{
        apps::morpho::{self, IBlueBundlesV1, IVaultBundlesV1},
        engine::Engine,
        filters::blocklist::Blocklist,
        simulate::anvil::AnvilSimulator,
    },
    serde_json::Value,
    std::sync::Arc,
};

const DOMAIN: &str = "app.morpho.org";
const ATTACKER: Address = address!("00000000000000000000000000000000DeaDBeef");
const BUNDLE_SUPPLY: B256 =
    b256!("03cd5f6044ec3d22c59445686dd7bcb1208536573abab75b3e472de1e0750513");
const VAULT_DEPOSIT: B256 =
    b256!("af98d6645771d98d1bdc08bb6539b98fe4d775461579531998ebd5e9151181d8");

/// Real mainnet transactions the policy signs.
const SIGNED: &[(&str, B256)] = &[
    ("BlueBundlesV1 supply", BUNDLE_SUPPLY),
    (
        "BlueBundlesV1 supply collateral and borrow",
        b256!("b50a903fdf54459d1995bdda652d5cfa8ae868fe214beef79ec84996224d5518"),
    ),
    (
        "BlueBundlesV1 repay and withdraw collateral",
        b256!("e9d9591ac2888d4a63714e6fce487c527d7dc8c2aa1c2e9354d03502f9c7c348"),
    ),
    (
        "BlueBundlesV1 withdraw",
        b256!("69ad8f60d40d4598bb46229dcda0d0f2e63b479ddd37808ef61970757b9c7481"),
    ),
    ("VaultBundlesV1 deposit", VAULT_DEPOSIT),
    (
        "VaultBundlesV1 withdraw",
        b256!("276d73aec91664648542b16d2c0cec4e1a63dfe0b4b695cbc9673ba2aa33d02f"),
    ),
    (
        "Morpho Blue setAuthorization(BlueBundlesV1)",
        b256!("c008e0f0406b20ee7bf0d5414b944f69a8cd3e37001a5f1fff1f8961051c1402"),
    ),
    (
        "BlueBundlesV1 borrow with a signed authorization",
        b256!("144257f84a800959fcb7e0ed7dc41af5db07b9cef36704f46ee570988b7724e0"),
    ),
    (
        "approve USDC to Morpho Blue",
        b256!("46c246b82359898be4fdd63869626d42d172fb68994bd9e4c704d85d66cbbfaf"),
    ),
];

#[tokio::test]
async fn real_morpho_transactions_are_signed() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let policy = morpho::policy()?;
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
        policy: morpho::policy()?,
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
async fn a_supply_into_a_market_with_another_oracle_is_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let code = tampered(&url, BUNDLE_SUPPLY, |d| {
        let mut c = IBlueBundlesV1::blueBundlesV1SupplyCall::abi_decode(&d)?;
        c.marketParams.oracle = ATTACKER;
        Ok(c.abi_encode())
    })
    .await?;
    assert_eq!(code, "morpho_unlisted_market");
    Ok(())
}

#[tokio::test]
async fn a_supply_with_a_referral_fee_is_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let code = tampered(&url, BUNDLE_SUPPLY, |d| {
        let mut c = IBlueBundlesV1::blueBundlesV1SupplyCall::abi_decode(&d)?;
        c.referralFeePct = U256::from(10u64.pow(17));
        c.referralFeeRecipient = ATTACKER;
        Ok(c.abi_encode())
    })
    .await?;
    assert_eq!(code, "morpho_referral_fee");
    Ok(())
}

#[tokio::test]
async fn a_deposit_into_an_unlisted_vault_is_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let code = tampered(&url, VAULT_DEPOSIT, |d| {
        let mut c = IVaultBundlesV1::vaultBundlesV1DepositCall::abi_decode(&d)?;
        c.vault = ATTACKER;
        Ok(c.abi_encode())
    })
    .await?;
    assert_eq!(code, "morpho_unlisted_vault");
    Ok(())
}
