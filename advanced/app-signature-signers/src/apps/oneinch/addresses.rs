//! 1inch deployments, per chain. Every address here is copied from 1inch's own sources:
//!
//! - Aggregation Router v6, which is also the Limit Order Protocol v4 (one contract, the
//!   EIP-712 `verifyingContract` of every order):
//!   https://github.com/1inch/limit-order-protocol#deployments--audits-limit-orders-protocol-v4
//!   ("1inch Router v6 and 1inch Limit Order protocol v4 share a single address on each network"),
//!   and `ONE_INCH_LIMIT_ORDER_V4` in https://github.com/1inch/fusion-sdk/blob/main/src/constants.ts
//! - Fusion settlement extension (`SimpleSettlement`, `Settlement` on Ethereum):
//!   https://github.com/1inch/fusion-protocol/tree/master/deployments (`<chain>/SimpleSettlement.json`,
//!   `mainnet/Settlement.json`)
//! - Limit-order fee extension (`FeeTaker`) and `NativeOrderFactory` (orders that sell the native
//!   token): https://github.com/1inch/limit-order-protocol/tree/master/deployments
//!   (`<chain>/FeeTaker.json`, `<chain>/NativeOrderFactory.json`)
//! - Fusion+ (cross-chain) `EscrowFactory` and the `TRUE_ERC20` taker-asset placeholder of
//!   cross-chain orders: https://github.com/1inch/cross-chain-sdk/blob/master/src/deployments.ts
//!
//! The aggregation executors that the generic `swap` calls aren't published by 1inch; see
//! `ONEINCH_EXECUTORS` in `mod.rs`.
//!
//! A chain missing here is refused (fail closed). zkSync Era and HyperEVM use other router
//! addresses and aren't listed.

use {
    crate::chains::{ARBITRUM, AVALANCHE, BASE, BNB, ETHEREUM, OPTIMISM, POLYGON, UNICHAIN},
    alloy::primitives::{Address, address},
};

/// Chains where every contract below is deployed at the listed address.
pub const CHAINS: &[u64] = &[
    ETHEREUM, OPTIMISM, BNB, UNICHAIN, POLYGON, BASE, ARBITRUM, AVALANCHE,
];

/// Aggregation Router v6 / Limit Order Protocol v4: the same address on every chain in [`CHAINS`].
pub const ROUTER_V6: Address = address!("111111125421cA6dc452d289314280a0f8842A65");

/// Fusion's settlement extension (auction, whitelist, fee split): the order `receiver` when the
/// order carries fees, with the real receiver inside the extension.
pub const FUSION_SETTLEMENT: Address = address!("2Ad5004c60e16E54d5007C80CE329Adde5B51Ef5");

/// The limit-order fee extension: the order `receiver` of limit orders with fees.
pub const FEE_TAKER: Address = address!("c0DFdB9E7a392c3dBBE7c6FBe8FBC1789C9FE05e");

/// Creates a per-order clone that wraps the native token and makes it the order's maker.
pub const NATIVE_ORDER_FACTORY: Address = address!("e12E0f117d23a5ccc57f8935CD8c4E80cD91FF01");

/// Fusion+ escrow factory (the cross-chain order's extension and post-interaction).
pub const ESCROW_FACTORY: Address = address!("03a25b3215a0e5c15cf23ac4d2e5cf86c0ff7efa");

/// The `takerAsset` placeholder of every Fusion+ order on these chains: the real destination
/// token is inside the order's extension.
pub const TRUE_ERC20: Address = address!("da0000d4000015a526378bb6fafc650cea5966f8");

/// 1inch's marker for the native token in `swap` descriptions.
pub const ETH_MARKER: Address = address!("EeeeeEeeeEeEeeEeEeEeeEEEeeeeEeeeeeeeEEeE");

/// The contracts of 1inch on `chain_id`, if it is supported.
#[derive(Debug, Clone, Copy)]
pub struct Deployment {
    pub router: Address,
    pub wrapped_native: Address,
}

pub fn deployment(chain_id: u64) -> Option<Deployment> {
    if !CHAINS.contains(&chain_id) {
        return None;
    }
    Some(Deployment {
        router: ROUTER_V6,
        wrapped_native: crate::chains::wrapped_native(chain_id)?,
    })
}

/// Contracts an order's `receiver` may be when the real receiver is inside the extension.
pub const EXTENSION_RECEIVERS: &[Address] = &[FUSION_SETTLEMENT, FEE_TAKER, ESCROW_FACTORY];
