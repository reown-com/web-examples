//! Pendle V2 deployments, per chain.
//!
//! Sources:
//! - Router, limit router, PendleSwap, reflector, treasury, wrapped native: Pendle's deployment
//!   files, https://github.com/pendle-finance/pendle-core-v2-public/tree/main/deployments
//!   (`<chainId>-core.json`), also listed at https://docs.pendle.finance/Developers/Deployments.
//! - PendleSwap's refund receiver: its `REFUND_RECEIVER()` (immutable), read on each chain.
//! - Markets: `markets.rs`, from Pendle's API.
//! - Aggregators PendleSwap calls: KyberSwap's MetaAggregationRouterV2
//!   (https://docs.kyberswap.com/reference/router-contracts), 1inch's AggregationRouterV6
//!   (https://portal.1inch.dev/documentation/contracts/aggregation-protocol/aggregation-introduction)
//!   and 0x's AllowanceHolder (https://0x.org/docs/introduction/0x-cheat-sheet), each at the same
//!   address on every chain listed here.

use {
    super::markets::{MARKETS, Market},
    crate::chains::{ARBITRUM, BASE, BNB, ETHEREUM, wrapped_native},
    alloy::primitives::{Address, address},
};

pub const CHAINS: &[u64] = &[ETHEREUM, BNB, BASE, ARBITRUM];

/// The router (a diamond-style proxy over the action facets), the same on every chain.
pub const ROUTER: Address = address!("888888888889758F76e7103c6CbF23ABbF58F946");
pub const LIMIT_ROUTER: Address = address!("000000000000c9B3E2C3Ec88B1B4c0cD853f4321");
pub const PENDLE_SWAP: Address = address!("d4F480965D2347d421F1bEC7F545682E5Ec2151D");
/// Returns tokens to the router for `callAndReflect`.
pub const REFLECTOR: Address = address!("30544e00Cf296B34A9eE59E5540Ae2f9CCCD55DD");
/// PendleSwap sends any input it didn't swap here (dust).
pub const REFUND_RECEIVER: Address = address!("1FcCC097db89A86Bfc474A1028F93958295b1Fb7");

pub const KYBERSWAP: Address = address!("6131B5fae19EA4f9D964eAc0408E4408b66337b5");
pub const ONE_INCH_V6: Address = address!("111111125421cA6dc452d289314280a0f8842A65");
pub const ZEROX_ALLOWANCE_HOLDER: Address = address!("0000000000001fF3684f28c67538d4D072C22734");

#[derive(Debug, Clone)]
pub struct Deployment {
    pub chain_id: u64,
    /// Receives Pendle's share of swap fees and yield.
    pub treasury: Address,
    pub wrapped_native: Address,
}

pub fn deployment(chain_id: u64) -> Option<Deployment> {
    let treasury = match chain_id {
        ETHEREUM => address!("8270400d528c34e1596EF367eeDEc99080A1b592"),
        BNB => address!("d77E9062c6DF3F2d1CB5Bf45855fa1E7712A059e"),
        BASE | ARBITRUM => address!("CbCb48e22622a3778b6F14C2f5d258Ba026b05e6"),
        _ => return None,
    };
    Some(Deployment { chain_id, treasury, wrapped_native: wrapped_native(chain_id)? })
}

/// The markets known for a chain: the generated list plus `extra` (from `PENDLE_EXTRA_MARKETS`).
#[derive(Debug, Clone, Default)]
pub struct Book {
    pub extra: Vec<Market>,
}

impl Book {
    fn all(&self, chain_id: u64) -> impl Iterator<Item = &Market> {
        MARKETS.iter().chain(self.extra.iter()).filter(move |m| m.chain_id == chain_id)
    }

    pub fn market(&self, chain_id: u64, market: Address) -> Option<Market> {
        self.all(chain_id).find(|m| m.market == market).copied()
    }

    pub fn by_sy(&self, chain_id: u64, sy: Address) -> Option<Market> {
        self.all(chain_id).find(|m| m.sy == sy).copied()
    }

    pub fn by_yt(&self, chain_id: u64, yt: Address) -> Option<Market> {
        self.all(chain_id).find(|m| m.yt == yt).copied()
    }
}
