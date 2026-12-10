//! CoW Protocol deployments, per chain. Every address here is copied from CoW's own sources:
//!
//! - GPv2Settlement, GPv2VaultRelayer: https://github.com/cowprotocol/contracts/blob/main/networks.json
//!   (also `SETTLEMENT_CONTRACT` / `VAULT_RELAYER` in `@cowprotocol/sdk-config`,
//!   https://github.com/cowprotocol/cow-sdk/blob/main/packages/config/src/chains/const/contracts.ts,
//!   and https://docs.cow.fi/cow-protocol/reference/contracts/core).
//! - CoWSwapEthFlow (production): https://github.com/cowprotocol/ethflowcontract/blob/main-artifacts/networks.prod.json
//!   (also `ETH_FLOW_ADDRESS` in the same `contracts.ts`). The barn (staging) deployment isn't listed.
//! - CoWSwapEthFlow v1.0.0 (legacy, only to cancel and refund old orders):
//!   https://github.com/cowprotocol/ethflowcontract/blob/v1.0.0-artifacts/networks.prod.json
//! - Wrapped native tokens: `WRAPPED_NATIVE_CURRENCIES` in `@cowprotocol/sdk-config`
//!   (https://github.com/cowprotocol/cow-sdk/blob/main/packages/config/src/constants/wrappedTokens.ts).
//! - Chains: `TRADABLE_SUPPORTED_CHAINS` in `@cowprotocol/sdk-config`
//!   (https://github.com/cowprotocol/cow-sdk/blob/main/packages/config/src/chains/const/chainIds.ts),
//!   limited to chains where the settlement contract is in `networks.json`. Optimism is only a
//!   bridging destination in CoW Swap, so it isn't listed.

use {
    crate::chains::{self, ARBITRUM, AVALANCHE, BASE, BNB, ETHEREUM, POLYGON},
    alloy::primitives::{Address, address},
};

pub const GNOSIS: u64 = 100;

/// Chains the policy signs for.
pub const CHAINS: &[u64] = &[ETHEREUM, BNB, GNOSIS, POLYGON, BASE, ARBITRUM, AVALANCHE];

/// GPv2Settlement: the same address on every chain. Orders are EIP-712 signed for it.
pub const SETTLEMENT: Address = address!("9008D19f58AAbD9eD0D60971565AA8510560ab41");
/// GPv2VaultRelayer: the only contract users approve; it pulls sell tokens during settlement.
pub const VAULT_RELAYER: Address = address!("C92E8bdf79f0507f65a392b0ab4667716BFE0110");
/// CoWSwapEthFlow, production: native-token sell orders.
pub const ETH_FLOW: Address = address!("ba3cb449bd2b4adddbc894d8697f5170800eadec");
/// CoWSwapEthFlow v1.0.0 (Ethereum and Gnosis only): legacy orders may still be cancelled.
pub const ETH_FLOW_V1: Address = address!("40A50cf069e992AA4536211B23F286eF88752187");
/// The `buyToken` placeholder meaning "the chain's native token" (`ETH_ADDRESS` in the SDK).
pub const NATIVE_PLACEHOLDER: Address = address!("EeeeeEeeeEeEeeEeEeEeeEEEeeeeEeeeeeeeEEeE");

#[derive(Debug, Clone)]
pub struct Deployment {
    pub wrapped_native: Address,
    /// Eth-flow contracts whose orders may be cancelled here.
    pub eth_flow_cancel: Vec<Address>,
}

pub fn deployment(chain_id: u64) -> Option<Deployment> {
    if !CHAINS.contains(&chain_id) {
        return None;
    }
    let wrapped_native = match chain_id {
        // WXDAI, from the SDK's WRAPPED_NATIVE_CURRENCIES.
        GNOSIS => address!("e91D153E0b41518A2Ce8Dd3D7944Fa863463a97d"),
        c => chains::wrapped_native(c)?,
    };
    let mut eth_flow_cancel = vec![ETH_FLOW];
    if chain_id == ETHEREUM || chain_id == GNOSIS {
        eth_flow_cancel.push(ETH_FLOW_V1);
    }
    Some(Deployment {
        wrapped_native,
        eth_flow_cancel,
    })
}
