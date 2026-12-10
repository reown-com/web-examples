//! Rocket Pool contracts on Ethereum mainnet.
//!
//! Rocket Pool's network contracts are resolved through RocketStorage, the one address that never
//! changes: `RocketStorage.getAddress(keccak256(abi.encodePacked("contract.address", name)))`.
//! Sources:
//! - Every Rocket Pool address below (RocketStorage, `rocketDepositPool` v1.4 "Saturn 1",
//!   `rocketTokenRETH`, `rocketVault`, `rocketDAOProtocolSettingsDeposit`, `rocketSwapRouter`):
//!   https://docs.rocketpool.net/protocol/contracts-integrations (source:
//!   https://github.com/rocket-pool/docs.rocketpool.net/blob/main/docs/en/protocol/contracts-integrations.md).
//!   Each network contract was also read back from RocketStorage on 2026-12-10 (block
//!   26602705) with `cast call 0x1d8f…0Fa46 'getAddress(bytes32)(address)' $(cast keccak …)`.
//! - RocketSwapRouter source: https://github.com/rocket-pool/rocketpool-router (verified on
//!   Sourcify; deployed in tx 0xe9113c1d…8dd1). Its constructor arguments
//!   name the Uniswap v3 SwapRouter, the rETH/WETH pool fee (500), the Balancer vault and the
//!   Balancer pool id used below.
//!
//! Rocket Pool upgrades replace network contracts (Atlas, Houston, Saturn each deployed a new
//! `rocketDepositPool`). After an upgrade, re-resolve these from RocketStorage: a retired deposit
//! pool is refused on purpose (it has been disabled by the protocol, and a stale address must
//! not stay signable).

use alloy::primitives::{Address, B256, address, b256};

pub const CHAINS: &[u64] = &[crate::chains::ETHEREUM];

/// RocketStorage: the registry every other address is read from.
pub const ROCKET_STORAGE: Address = address!("1d8f8f00cfa6758d7bE78336684788Fb0ee0Fa46");
/// RocketStorage `rocketDepositPool` (Saturn).
pub const DEPOSIT_POOL: Address = address!("CE15294273CFb9D9b628F4D61636623decDF4fdC");
/// RocketStorage `rocketTokenRETH`.
pub const RETH: Address = address!("ae78736Cd615f374D3085123A210448E74Fc6393");
/// RocketStorage `rocketVault`: holds the deposit pool's ETH.
pub const VAULT: Address = address!("3bDC69C4E5e13E52A65f5583c23EFB9636b469d6");
/// RocketStorage `rocketDAOProtocolSettingsDeposit`: deposit limits and fee (read by the
/// swap router during `swapTo`).
pub const DEPOSIT_SETTINGS: Address = address!("227BE8dD01DF8ad9BED0178e4F8cEC2996C5c365");
/// RocketSwapRouter (rocket-pool/rocketpool-router).
pub const SWAP_ROUTER: Address = address!("16D5A408e807db8eF7c578279BEeEe6b228f1c1C");

/// The swap router's venues (its constructor arguments, see above).
/// Uniswap v3 SwapRouter.
pub const UNISWAP_V3_ROUTER: Address = address!("E592427A0AEce92De3Edee1F18E0157C05861564");
/// Uniswap v3 rETH/WETH 0.05% pool: `UniswapV3Factory.getPool(rETH, WETH, 500)`.
pub const UNISWAP_RETH_WETH_POOL: Address = address!("a4e0faA58465A2D369aa21B3e42d43374c6F9613");
/// Balancer v2 vault.
pub const BALANCER_VAULT: Address = address!("BA12222222228d8Ba445958a75a0704d566BF2C8");
/// The Balancer rETH/WETH pool id the router swaps through (its first 20 bytes are the pool).
pub const BALANCER_POOL_ID: B256 =
    b256!("1e19cf2d73a72ef1332c882f20534b6519be0276000200000000000000000112");

/// WETH: the swap router wraps and unwraps through it.
pub fn weth() -> Address {
    crate::chains::wrapped_native(crate::chains::ETHEREUM).expect("mainnet WETH")
}

/// Contracts that may end up holding value after a Rocket Pool request.
pub fn counterparties() -> [Address; 6] {
    [
        DEPOSIT_POOL,
        VAULT,
        RETH,
        weth(),
        UNISWAP_RETH_WETH_POOL,
        BALANCER_VAULT,
    ]
}

/// Contracts value only passes through.
pub const TRANSIT: [Address; 2] = [SWAP_ROUTER, UNISWAP_V3_ROUTER];
