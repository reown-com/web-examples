//! Fork tests: real Ethereum mainnet ether.fi transactions, replayed through the whole pipeline
//! on an anvil fork at the block before each one, at that block's time.
//!
//! `RPC_URL_1=<archive RPC> cargo test --test fork_etherfi` (skipped without `RPC_URL_1`).
//!
//! The transactions were found through the ether.fi contracts' own events (LiquidityPool
//! `Deposit`, WithdrawRequestNFT `WithdrawRequestCreated` / `WithdrawRequestClaimed`,
//! RedemptionManager `Redeemed`, BoringVault `Enter`, BoringOnChainQueue
//! `OnChainWithdrawRequested` / `OnChainWithdrawCancelled`) in blocks 26577499-26602646, sent by
//! wallets straight to the contracts the app uses. The negative cases take a real transaction and
//! change one thing an attacker would.

mod common;

use {
    alloy::primitives::{Address, B256, address, b256},
    app_signature_signers::{
        apps::etherfi, engine::Engine, filters::blocklist::Blocklist, policy::codes,
        simulate::anvil::AnvilSimulator,
    },
    std::sync::Arc,
};

const DOMAIN: &str = "app.ether.fi";
const ATTACKER: Address = address!("00000000000000000000000000000000DeaDBeef");

/// Real mainnet transactions the policy signs.
const SIGNED: &[(&str, B256)] = &[
    (
        "stake ETH for eETH, LiquidityPool.deposit() (26602233)",
        b256!("3be28d3fb18ca43e8097d11829a344fd11310ef8ce579aa48aa18d38f4270839"),
    ),
    (
        "stake ETH for weETH, DepositAdapter.depositETHForWeETH (26600914)",
        b256!("5584f51f8c1aa92ba5d0b536bf8ed384f6f6f31c324ce81b6be196398155d1c9"),
    ),
    (
        "approve eETH to weETH (26594535)",
        b256!("20eceff32de9272c68d88bd2b5b26b106897fc6044a5c9eb954bc0342476c49b"),
    ),
    (
        "wrap eETH, weETH.wrap (26594537)",
        b256!("23eaf8c12b6360335820267b4df0a9873b04677093b9bf714f8c0428d12ac2a8"),
    ),
    (
        "unwrap weETH, weETH.unwrap (26602129)",
        b256!("5d46ae086b6ab6f405403c5da59f37f314fe1da89aa4385ecd1bd0d4f9a9c4a3"),
    ),
    (
        "queue a withdrawal from eETH, LiquidityPool.requestWithdraw (26602484)",
        b256!("56f4f3b20d989f27d50045855a4826f043fafc8f27a1d0214a1a7c10b84e61d4"),
    ),
    (
        "approve weETH to the WeETHWithdrawAdapter (26602644)",
        b256!("b4f7d264ebae0e5af0875e193390f3624e5425c4efdd0d527431374f341a716e"),
    ),
    (
        "queue a withdrawal from weETH, WeETHWithdrawAdapter.requestWithdraw (26602646)",
        b256!("006075a218336ec06afb58aefe016efdb4d743aab27452f3216e72cfb7326622"),
    ),
    (
        "claim a withdrawal, WithdrawRequestNFT.claimWithdraw (26598096)",
        b256!("ece859cb545b8034c64cfea3e8fe7e68129ee48811c696847fd416c74265580e"),
    ),
    (
        "claim three withdrawals, WithdrawRequestNFT.batchClaimWithdraw (26598323)",
        b256!("85d1c3b708232eb38bbf7bcfb5e61fd6476caed25d330663c98bac6d0d14867f"),
    ),
    (
        "instant redemption of eETH to stETH, RedemptionManager.redeemEEth (26594529)",
        b256!("1c87aff2e8b080ff45a9f9d69f953e307fddd3932a08472c16392974f19d018c"),
    ),
    (
        "Liquid ETH deposit of ETH, Teller.deposit (26601738)",
        b256!("f3450358bd10ae90d19028190841a13059b12402d0d1b81c0d62d616610f3bd4"),
    ),
    (
        "approve USDC to the Liquid USD vault (26602375)",
        b256!("1cfc4f8df27ca1ed8fad3d770b4d9ccfb652f820e683e9fe3d0351a8d5ac18a5"),
    ),
    (
        "Liquid USD deposit of USDC, Teller.deposit (26602381)",
        b256!("31c0f0f0e93662dbab58af2bd796f08f4c5d4259c3eb76a724aa70c60e2c237e"),
    ),
    (
        "Liquid ETH withdraw request, requestOnChainWithdrawWithPermit (26601006)",
        b256!("14b6735428f6466984995fb2367a284c4b05cacb976179f05f7c142c9b7117fe"),
    ),
    (
        "Liquid USD withdraw request, requestOnChainWithdrawWithPermit (26595555)",
        b256!("fed89107b1cbcf1ae837dd4bb7a4e8eac44ffec0cfc813f8aa1f5d080d4b4df9"),
    ),
    (
        "Liquid ETH withdraw cancel, cancelOnChainWithdraw (26577499)",
        b256!("56ccf605b863724282f82fe823d5aaf9edc933dec37e2d292b2b756308a8b807"),
    ),
];

#[tokio::test]
async fn real_etherfi_transactions_are_signed() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let policy = etherfi::policy()?;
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

async fn decide_at(url: &str, r: &common::Replay, json: &str) -> Result<(), &'static str> {
    let engine = Engine {
        policy: etherfi::policy().unwrap(),
        simulator: Some(Arc::new(AnvilSimulator::pinned(
            1,
            url.to_owned(),
            r.block - 1,
        ))),
        blocklist: Blocklist::default(),
        sign_connections: true,
    };
    engine
        .decide(json, DOMAIN, r.timestamp)
        .await
        .map(|_| ())
        .map_err(|e| e.code)
}

fn lower(a: Address) -> String {
    format!("{a:?}").trim_start_matches("0x").to_lowercase()
}

#[tokio::test]
async fn claiming_someone_elses_withdrawal_is_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    // A real claim sent by an account that isn't the request's owner: the contract pays the
    // owner, so the sender would pay gas for a stranger's ETH (or an attacker's batch could hide
    // it among the user's own claims).
    let hash = b256!("5ce5692c3f1d7ceebde0ecf6b18a99a0dfe9f7c37920e9972771401f423fc5b7");
    let verdict = common::decide(etherfi::policy()?, &url, 1, hash, DOMAIN).await?;
    assert_eq!(verdict.unwrap_err().code, codes::UNEXPECTED_FLOW);
    Ok(())
}

#[tokio::test]
async fn a_withdrawal_queued_for_someone_else_is_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    // LiquidityPool.requestWithdraw(recipient = the sender): the recipient becomes the attacker.
    let hash = b256!("56f4f3b20d989f27d50045855a4826f043fafc8f27a1d0214a1a7c10b84e61d4");
    let r = common::replay_of(&url, 1, hash).await?;
    let sender = address!("1ba03b643c10c6a1be5c3b8a1616c261146da69c");
    let data_owner = format!("000000000000000000000000{}", lower(sender));
    let json = r.request_json.replacen(
        &data_owner,
        &format!("000000000000000000000000{}", lower(ATTACKER)),
        1,
    );
    assert_ne!(json, r.request_json);
    assert_eq!(decide_at(&url, &r, &json).await, Err(codes::RECIPIENT));
    Ok(())
}

#[tokio::test]
async fn a_redemption_paid_to_someone_else_is_refused() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let hash = b256!("1c87aff2e8b080ff45a9f9d69f953e307fddd3932a08472c16392974f19d018c");
    let r = common::replay_of(&url, 1, hash).await?;
    let sender = address!("46cba1e9b1e5db32da28428f2fb85587bcb785e7");
    let json = r.request_json.replacen(
        &format!("000000000000000000000000{}", lower(sender)),
        &format!("000000000000000000000000{}", lower(ATTACKER)),
        1,
    );
    assert_ne!(json, r.request_json);
    assert_eq!(decide_at(&url, &r, &json).await, Err(codes::RECIPIENT));
    Ok(())
}

#[tokio::test]
async fn the_same_deposit_from_another_account_carries_a_strangers_referral() -> anyhow::Result<()>
{
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    // The app tags DepositAdapter deposits with the depositor's own address. Sent from another
    // account, the referral is a third party's.
    let hash = b256!("5584f51f8c1aa92ba5d0b536bf8ed384f6f6f31c324ce81b6be196398155d1c9");
    let r = common::replay_of(&url, 1, hash).await?;
    let sender = address!("c6d5df1eb1e319ee8ed949ce7be295759fcb9c00");
    let json = r.request_json.replacen(
        &format!("\"0x{}\"", lower(sender)),
        &format!("\"0x{}\"", lower(ATTACKER)),
        1,
    );
    assert_ne!(json, r.request_json);
    assert_eq!(
        decide_at(&url, &r, &json).await,
        Err("etherfi_unknown_referral")
    );
    Ok(())
}

#[tokio::test]
async fn the_same_claim_from_an_account_without_the_nft_fails() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    // Statically identical, but the ETH goes to the NFT's owner, not to this sender.
    let hash = b256!("ece859cb545b8034c64cfea3e8fe7e68129ee48811c696847fd416c74265580e");
    let r = common::replay_of(&url, 1, hash).await?;
    let sender = address!("779bcb33b52202748d1fb8c49516b7a7df934304");
    let json = r.request_json.replacen(
        &format!("\"0x{}\"", lower(sender)),
        &format!("\"0x{}\"", lower(ATTACKER)),
        1,
    );
    assert_ne!(json, r.request_json);
    assert_eq!(
        decide_at(&url, &r, &json).await,
        Err(codes::UNEXPECTED_FLOW)
    );
    Ok(())
}
