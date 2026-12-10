//! OpenSea's Seaport deployment, per chain. Every address is copied from OpenSea's own sources:
//!
//! - Seaport 1.6 and the ConduitController, the same address on every chain:
//!   https://github.com/ProjectOpenSea/seaport/blob/main/docs/Deployments.md and
//!   `CROSS_CHAIN_SEAPORT_V1_6_ADDRESS` in
//!   https://github.com/ProjectOpenSea/seaport-js/blob/main/src/constants.ts
//! - OpenSea's conduit keys and conduits, fee recipient and signed zone:
//!   `OPENSEA_CONDUIT_KEY`, `OPENSEA_CONDUIT_ADDRESS`, `OPENSEA_CONDUIT_KEY_2`,
//!   `OPENSEA_CONDUIT_ADDRESS_2`, `OPENSEA_FEE_RECIPIENT`, `OPENSEA_SIGNED_ZONE_V2` in
//!   https://github.com/ProjectOpenSea/opensea-js/blob/main/src/constants.ts
//! - Payment currencies per chain: `getListingPaymentToken` / `getOfferPaymentToken` in
//!   https://github.com/ProjectOpenSea/opensea-js/blob/main/src/utils/chain.ts
//!
//! OpenSea's "alternate protocol" chains (Gunzilla, Somnia, MegaETH: another Seaport, conduit,
//! zone and fee recipient) aren't listed, so they are refused.

use {
    crate::chains::{self, ARBITRUM, AVALANCHE, BASE, ETHEREUM, OPTIMISM, POLYGON, UNICHAIN},
    alloy::primitives::{Address, B256, address, b256},
};

/// Seaport 1.6 (`CROSS_CHAIN_SEAPORT_V1_6_ADDRESS`). OpenSea signs and fills only 1.6 orders.
pub const SEAPORT_V1_6: Address = address!("0000000000000068F116a894984e2DB1123eB395");
/// Seaport's EIP-712 domain `name` and `version` (`SEAPORT_CONTRACT_NAME`,
/// `SEAPORT_CONTRACT_VERSION_V1_6`).
pub const SEAPORT_NAME: &str = "Seaport";
pub const SEAPORT_VERSION: &str = "1.6";

/// `OPENSEA_CONDUIT_KEY` / `OPENSEA_CONDUIT_ADDRESS`: the default conduit.
pub const CONDUIT_KEY: B256 =
    b256!("0000007b02230091a7ed01230072f7006a004d60a8d4e71d599b8104250f0000");
pub const CONDUIT: Address = address!("1e0049783f008a0085193e00003d00cd54003c71");
/// `OPENSEA_CONDUIT_KEY_2` / `OPENSEA_CONDUIT_ADDRESS_2`: the conduit on newer chains.
pub const CONDUIT_KEY_2: B256 =
    b256!("61159fefdfada89302ed55f8b9e89e2d67d8258712b3a3f89aa88525877f1d5e");
pub const CONDUIT_2: Address = address!("963f00d3ff000064ffcba824b800c0000000c300");

/// `OPENSEA_FEE_RECIPIENT`: OpenSea's marketplace fee.
pub const FEE_RECIPIENT: Address = address!("0000a26b00c1F0DF003000390027140000fAa719");
/// `OPENSEA_SIGNED_ZONE_V2`: the zone OpenSea's restricted orders use.
pub const SIGNED_ZONE_V2: Address = address!("000056F7000000EcE9003ca63978907a00FFD100");

/// Bridged WETH on Polygon, OpenSea's listing and offer currency there.
pub const POLYGON_WETH: Address = address!("7ceB23fD6bC0adD59E62ac25578270cFf1b9f619");

pub const CHAINS: &[u64] = &[
    ETHEREUM, OPTIMISM, UNICHAIN, POLYGON, BASE, ARBITRUM, AVALANCHE,
];

#[derive(Debug, Clone)]
pub struct Deployment {
    pub chain_id: u64,
    pub seaport: Address,
    /// Conduit keys orders may name, with the conduit each resolves to.
    pub conduits: Vec<(B256, Address)>,
    pub fee_recipient: Address,
    pub zones: Vec<Address>,
    /// The chain's "ETH": currencies OpenSea prices listings and offers in, worth one another
    /// 1:1 (native and its wrapped token). The zero address is the native token. Floor prices
    /// are in this unit.
    pub base_currencies: Vec<Address>,
    /// The chain's wrapped native token (`deposit` / `withdraw`).
    pub wrapped_native: Address,
}

impl Deployment {
    pub fn conduit_keys(&self) -> impl Iterator<Item = B256> + '_ {
        self.conduits.iter().map(|(k, _)| *k)
    }

    pub fn conduit_addresses(&self) -> impl Iterator<Item = Address> + '_ {
        self.conduits.iter().map(|(_, a)| *a)
    }
}

pub fn deployment(chain_id: u64) -> Option<Deployment> {
    let wrapped_native = chains::wrapped_native(chain_id)?;
    let base_currencies = match chain_id {
        // Listings in ETH, offers in WETH.
        ETHEREUM | OPTIMISM | UNICHAIN | BASE | ARBITRUM => vec![Address::ZERO, wrapped_native],
        // Listings and offers in bridged WETH; POL isn't OpenSea's currency there.
        POLYGON => vec![POLYGON_WETH],
        // Listings and offers in WAVAX, purchases in AVAX.
        AVALANCHE => vec![Address::ZERO, wrapped_native],
        _ => return None,
    };
    Some(Deployment {
        chain_id,
        seaport: SEAPORT_V1_6,
        conduits: vec![(CONDUIT_KEY, CONDUIT), (CONDUIT_KEY_2, CONDUIT_2)],
        fee_recipient: FEE_RECIPIENT,
        zones: vec![SIGNED_ZONE_V2],
        base_currencies,
        wrapped_native,
    })
}
