//! Addresses shared by every app: Permit2 and each chain's wrapped native token. App-specific
//! addresses live in `src/apps/<app>/addresses.rs`.

use alloy::primitives::{Address, address};

/// Permit2, the same address on every chain (CREATE2).
/// Source: https://docs.uniswap.org/contracts/v4/deployments and
/// https://github.com/Uniswap/permit2 ("Permit2 is deployed to 0x000000000022D473030F116dDEE9F6B43aC78BA3").
pub const PERMIT2: Address = address!("000000000022D473030F116dDEE9F6B43aC78BA3");

pub const ETHEREUM: u64 = 1;
pub const OPTIMISM: u64 = 10;
pub const BNB: u64 = 56;
pub const UNICHAIN: u64 = 130;
pub const POLYGON: u64 = 137;
pub const BASE: u64 = 8453;
pub const ARBITRUM: u64 = 42161;
pub const AVALANCHE: u64 = 43114;

/// The chain's canonical wrapped native token (WETH9 or equivalent), which wraps with
/// `deposit()` / `withdraw(uint256)` and emits `Deposit` / `Withdrawal`.
pub fn wrapped_native(chain_id: u64) -> Option<Address> {
    Some(match chain_id {
        ETHEREUM => address!("C02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2"),
        // OP Stack predeploy.
        OPTIMISM | BASE | UNICHAIN => address!("4200000000000000000000000000000000000006"),
        ARBITRUM => address!("82aF49447D8a07e3bd95BD0d56f35241523fBab1"),
        // WPOL (formerly WMATIC).
        POLYGON => address!("0d500B1d8E8eF31E21C99d1Db9A6444d3ADf1270"),
        BNB => address!("bb4CdB9CBd36B01bD1cBaEBF2De08d9173bc095c"),
        AVALANCHE => address!("B31f66AA3C1e785363F0875A1B74E27b85FD66c7"),
        _ => return None,
    })
}

/// The environment variable holding the RPC URL for `chain_id`, e.g. `RPC_URL_1`.
pub fn rpc_env(chain_id: u64) -> String {
    format!("RPC_URL_{chain_id}")
}
