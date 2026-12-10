//! Blur's contracts (Ethereum mainnet only).
//!
//! Source: Blur Foundation's contracts page, https://docs.blur.foundation/contracts (offline
//! since blur.io closed on 2026-11-12; archived at
//! https://web.archive.org/web/20261012210928/https://docs.blur.foundation/contracts), which
//! lists the Blur Exchange proxy, the Blur Exchange V2 proxy, the Bid Pool (BlurPool) and the
//! Lending contract (Blend).
//!
//! The execution delegates and matching policies aren't on that page. They are read from the
//! verified constructor arguments of the implementations behind those proxies (Etherscan /
//! Blockscout): `BlurExchangeV2(delegate, pool, proxy)` at 0x5fa6…7837 names the V2 delegate;
//! `Blend(pool, exchange, exchangeV2, sellMatchingPolicy, bidMatchingPolicy, delegate,
//! delegateV2)` at 0xB258…Ea56 names both delegates and the two V1 matching policies.

use alloy::primitives::{Address, address};

/// Blur Exchange (V1) proxy.
pub const EXCHANGE_V1: Address = address!("000000000000ad05ccc4f10045630fb830b95127");
/// Blur Exchange V2 proxy.
pub const EXCHANGE_V2: Address = address!("b2ecfe4e4d61f8790bbb9de2d1259b9e2410cea5");
/// Bid Pool: BlurPool, the ETH balance bids and Blend loans are paid from (an ERC-20-like
/// ledger: `Transfer` events, `deposit`, `withdraw`).
pub const POOL: Address = address!("0000000000a39bb272e79075ade125fd351887ac");
/// Lending: Blend.
pub const BLEND: Address = address!("29469395eaf6f95920e59f858042f0e28d98a20b");
/// `ExecutionDelegate`: moves NFTs for V1 (and Blend's V1 paths); users approve it per
/// collection.
pub const DELEGATE_V1: Address = address!("00000000000111AbE46ff893f3B2fdF1F759a8A8");
/// The V2 delegate users approve per collection.
pub const DELEGATE_V2: Address = address!("2f18F339620a63e43f0839Eeb18D7de1e1Be4DfB");
/// V1 matching policies: `StandardPolicyERC721` for listings (Blend's `sellMatchingPolicy`) and
/// `SafeCollectionBidPolicyERC721` for collection bids (`bidMatchingPolicy`).
pub const SELL_POLICY: Address = address!("0000000000daB4A563819e8fd93dbA3b25BC3495");
pub const BID_POLICY: Address = address!("0000000000b92D5d043FaF7CECf7E2EE6aaeD232");
/// WETH, which V1 listings may be priced in (`BlurExchange.WETH`).
pub const WETH: Address = address!("C02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2");

/// Both versions' EIP-712 domain (`NAME`, `VERSION` in BlurExchange and Signatures.sol).
pub const DOMAIN_NAME: &str = "Blur Exchange";
pub const DOMAIN_VERSION: &str = "1.0";

pub const CHAINS: &[u64] = &[crate::chains::ETHEREUM];

/// What Blur prices in: ETH, WETH and BlurPool ETH, worth one another 1:1.
pub const BASE_CURRENCIES: &[Address] = &[Address::ZERO, WETH, POOL];
