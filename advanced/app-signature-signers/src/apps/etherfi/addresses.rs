//! ether.fi deployments on Ethereum mainnet. Every address is copied from ether.fi's own docs:
//!
//! - Staking, wrapping, withdrawals, redemptions:
//!   https://etherfi.gitbook.io/etherfi/developers/contracts-and-integrations/deployed-contracts
//!   (also listed in the Integration Guide,
//!   https://etherfi.gitbook.io/etherfi/developers/contracts-and-integrations/integration-guide).
//!   Source: https://github.com/etherfi-protocol/smart-contracts
//! - DepositAdapter and the stETH / wstETH addresses it takes:
//!   https://etherfi.gitbook.io/etherfi/developers/contracts-and-integrations/integration-guide/weeth-deposits-with-referrals
//! - Liquid vaults (Veda BoringVault, Teller, BoringOnChainQueue), one page per vault:
//!   https://etherfi.gitbook.io/etherfi/products/liquid/live-vaults/liquid-eth-vault,
//!   .../liquid-usd-vault, .../liquid-btc-vault.
//!   Source: https://github.com/Se7en-Seas/boring-vault
//!
//! Deposit and withdraw assets per vault are what each Teller's `assetData(asset)` and each
//! queue's `withdrawAssets(asset)` allow on-chain (checked when this list was written); the
//! token addresses are the ones those docs and the tokens' issuers publish. An asset missing here
//! is refused (fail closed), even if the vault starts accepting it.

use {
    crate::chains::ETHEREUM,
    alloy::primitives::{Address, address},
};

pub const CHAINS: &[u64] = &[ETHEREUM];

/// `LiquidityPool`: stake ETH for eETH, queue withdrawals (deployed-contracts page).
pub const LIQUIDITY_POOL: Address = address!("308861A430be4cce5502d0A12724771Fc6DaF216");
/// `eETH`, the rebasing liquid staking token (deployed-contracts page).
pub const EETH: Address = address!("35fA164735182de50811E8e2E824cFb9B6118ac2");
/// `weETH`, wrapped (non-rebasing) eETH (deployed-contracts page).
pub const WEETH: Address = address!("Cd5fE23C85820F7B72D0926FC9b05b43E359b7ee");
/// `DepositAdapter`: ETH / WETH / stETH / wstETH to weETH in one call (deployed-contracts page).
pub const DEPOSIT_ADAPTER: Address = address!("cfC6d9Bd7411962Bfe7145451A7EF71A24b6A7A2");
/// `Liquifier`: prices and holds the stETH the DepositAdapter takes (deployed-contracts page).
pub const LIQUIFIER: Address = address!("9FFDF407cDe9a93c47611799DA23924Af3EF764F");
/// `EtherFiRestaker`: holds the protocol's stETH, pays stETH redemptions (deployed-contracts page).
pub const RESTAKER: Address = address!("1B7a4C3797236A1C37f8741c0Be35c2c72736fFf");
/// `WithdrawRequestNFT`: queued withdrawals, one ERC-721 per request (deployed-contracts page).
pub const WITHDRAW_REQUEST_NFT: Address = address!("7d5706f6ef3F89B3951E23e557CDFBC3239D4E2c");
/// `WeETHWithdrawAdapter`: queue a withdrawal straight from weETH (deployed-contracts page).
pub const WEETH_WITHDRAW_ADAPTER: Address = address!("Fbfe6b9cEe0E555Bad7e2E7309EFFC75200cBE38");
/// `EtherFiRedemptionManager`: instant redemption for a capped exit fee (deployed-contracts page).
pub const REDEMPTION_MANAGER: Address = address!("DadEf1fFBFeaAB4f68A9fD181395F68b4e4E7Ae0");
/// ether.fi `Treasury`, which takes the treasury share of the instant-redemption exit fee
/// (deployed-contracts page; also `EtherFiRedemptionManager.treasury()`).
pub const TREASURY: Address = address!("0c83EAe1FE72c390A02E426572854931EefF93BA");

/// Lido stETH and wstETH (DepositAdapter guide; Lido's own deployed-contracts page agrees).
pub const STETH: Address = address!("ae7ab96520DE3A18E5e111B5EaAb095312D7fE84");
pub const WSTETH: Address = address!("7f39C581F595B53c5cb19bD0b3f8dA6c935E2Ca0");

/// WETH9, as in `crate::chains::wrapped_native(ETHEREUM)` (the DepositAdapter guide uses it too).
pub const WETH: Address = address!("C02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2");

/// The native-ETH sentinel the Teller and the RedemptionManager take as "ETH".
pub const NATIVE: Address = address!("EeeeeEeeeEeEeeEeEeEeeEEEeeeeEeeeeeeeEEeE");

// Tokens the Liquid vaults take (issuer addresses: Circle, Tether, BitGo, Coinbase; eBTC from
// ether.fi's deployed-contracts page).
pub const USDC: Address = address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48");
pub const USDT: Address = address!("dAC17F958D2ee523a2206206994597C13D831ec7");
pub const WBTC: Address = address!("2260FAC5E5542a773Aa44fBCfeDf7C193bc2C599");
pub const CBBTC: Address = address!("cbB7C0000aB88B473b1f5aFd9ef808440eed33Bf");
pub const EBTC: Address = address!("657e8C867D8B37dCC18fA4Caead9C45EB088C642");

/// One ether.fi Liquid vault (Veda BoringVault architecture).
#[derive(Debug, Clone, Copy)]
pub struct LiquidVault {
    pub name: &'static str,
    /// The `BoringVault`: the share token, and where deposits go.
    pub vault: Address,
    /// The `Teller` users deposit through.
    pub teller: Address,
    /// The `BoringOnChainQueue` users withdraw through.
    pub queue: Address,
    /// What `Teller.deposit` takes (`NATIVE` for ETH).
    pub deposit_assets: &'static [Address],
    /// What the queue pays out.
    pub withdraw_assets: &'static [Address],
}

pub const LIQUID_VAULTS: &[LiquidVault] = &[
    // https://etherfi.gitbook.io/etherfi/products/liquid/live-vaults/liquid-eth-vault
    LiquidVault {
        name: "Liquid ETH",
        vault: address!("f0bb20865277aBd641a307eCe5Ee04E79073416C"),
        teller: address!("9AA79C84b79816ab920bBcE20f8f74557B514734"),
        queue: address!("0D2dF071207E18Ca8638b4f04E98c53155eC2cE0"),
        deposit_assets: &[NATIVE, EETH, WEETH, WETH, STETH],
        withdraw_assets: &[WEETH],
    },
    // https://etherfi.gitbook.io/etherfi/products/liquid/live-vaults/liquid-usd-vault
    LiquidVault {
        name: "Liquid USD",
        vault: address!("08c6F91e2B681FaF5e17227F2a44C307b3C1364C"),
        teller: address!("4DE413a26fC24c3FC27Cc983be70aA9c5C299387"),
        queue: address!("38FC1BA73b7ED289955a07d9f11A85b6E388064A"),
        deposit_assets: &[USDC, USDT],
        withdraw_assets: &[USDC, USDT],
    },
    // https://etherfi.gitbook.io/etherfi/products/liquid/live-vaults/liquid-btc-vault
    LiquidVault {
        name: "Liquid BTC",
        vault: address!("5f46d540b6eD704C3c8789105F30E075AA900726"),
        teller: address!("8Ea0B382D054dbEBeB1d0aE47ee4AC433C730353"),
        queue: address!("77A2fd42F8769d8063F2E75061FC200014E41Edf"),
        deposit_assets: &[WBTC, CBBTC, EBTC],
        withdraw_assets: &[EBTC],
    },
];

pub fn vault_by_teller(teller: Address) -> Option<&'static LiquidVault> {
    LIQUID_VAULTS.iter().find(|v| v.teller == teller)
}

pub fn vault_by_queue(queue: Address) -> Option<&'static LiquidVault> {
    LIQUID_VAULTS.iter().find(|v| v.queue == queue)
}

/// Every ether.fi contract value may move into during an ether.fi request: the staking and
/// withdrawal contracts, the vaults, and the queues (shares wait there until a solver pays).
pub fn counterparties() -> impl Iterator<Item = Address> {
    [
        LIQUIDITY_POOL,
        WEETH,
        DEPOSIT_ADAPTER,
        LIQUIFIER,
        RESTAKER,
        WITHDRAW_REQUEST_NFT,
        WEETH_WITHDRAW_ADAPTER,
        REDEMPTION_MANAGER,
    ]
    .into_iter()
    .chain(LIQUID_VAULTS.iter().flat_map(|v| [v.vault, v.queue]))
}

/// Who `token`'s owner may approve (by `approve` or an EIP-2612 permit), and why. Empty: the
/// token has no ether.fi use, so approving it is refused.
pub fn spenders_for(token: Address) -> Vec<Address> {
    let mut s = Vec::new();
    match token {
        // wrap, queue a withdrawal, instant redemption.
        EETH => s.extend([WEETH, LIQUIDITY_POOL, REDEMPTION_MANAGER]),
        // queue a withdrawal from weETH, instant redemption.
        WEETH => s.extend([WEETH_WITHDRAW_ADAPTER, REDEMPTION_MANAGER]),
        // DepositAdapter paths.
        STETH | WSTETH | WETH => s.push(DEPOSIT_ADAPTER),
        _ => {}
    }
    for v in LIQUID_VAULTS {
        // Deposits: the BoringVault pulls the asset (the Teller only moves its caller's funds).
        if v.deposit_assets.contains(&token) {
            s.push(v.vault);
        }
        // Withdrawals: the queue pulls the shares.
        if token == v.vault {
            s.push(v.queue);
        }
    }
    s
}

/// Every contract any approval may go to.
pub fn all_spenders() -> impl Iterator<Item = Address> {
    [
        WEETH,
        LIQUIDITY_POOL,
        REDEMPTION_MANAGER,
        WEETH_WITHDRAW_ADAPTER,
        DEPOSIT_ADAPTER,
    ]
    .into_iter()
    .chain(LIQUID_VAULTS.iter().flat_map(|v| [v.vault, v.queue]))
}
