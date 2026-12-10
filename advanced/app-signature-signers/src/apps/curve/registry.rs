//! Curve's pools, gauges and LlamaLend markets, from Curve's own API.
//!
//! Curve pools, gauges and lending markets are deployed permissionlessly by factories: anyone can
//! create one, and curve.finance lists every one of them. No static list in this repository can
//! keep up, and the policy can't query chain state. So the operator loads Curve's API snapshot
//! at startup:
//!
//! - `CURVE_API_POOLS`: comma-separated paths to saved responses of
//!   `https://api.curve.finance/v1/getPools/all/<chain>` (`data.poolData[]`: `address`,
//!   `lpTokenAddress`, `gaugeAddress`, `coinsAddresses`, `underlyingCoins`, `basePoolAddress`,
//!   `zapAddress`, `blockchainId`). This is the list curve.finance itself shows.
//! - `CURVE_API_LENDING`: paths to `https://api.curve.finance/v1/getLendingVaults/all/<chain>`
//!   (`data.lendingVaultData[]`: vault `address`, `controllerAddress`, `ammAddress`,
//!   `gaugeAddress`, `assets.borrowed.address`, `assets.collateral.address`).
//!
//! A pool, gauge or market that isn't in the snapshot is refused (fail closed) until the
//! snapshot is refreshed (restart the service with new files).

use {
    super::addresses::{self, Market},
    alloy::primitives::Address,
    serde_json::Value,
    std::collections::BTreeMap,
};

/// One pool, as Curve's API describes it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pool {
    pub address: Address,
    /// The LP token (the pool itself for newer pools).
    pub lp_token: Address,
    pub gauge: Option<Address>,
    /// `coins(i)`, in order ([`addresses::NATIVE`] for ETH).
    pub coins: Vec<Address>,
    /// `exchange_underlying` / lending coins, in order (metapools: the coin, then the base
    /// pool's coins).
    pub underlying: Vec<Address>,
    /// A metapool's base pool.
    pub base_pool: Option<Address>,
    /// The pool's deposit zap, if it has one.
    pub zap: Option<Address>,
}

#[derive(Debug, Clone, Default)]
pub struct ChainRegistry {
    pub pools: BTreeMap<Address, Pool>,
    /// LP token → pool.
    pub by_lp: BTreeMap<Address, Address>,
    /// Gauge → the token staked in it (a pool's LP token, or a LlamaLend vault's shares).
    pub gauges: BTreeMap<Address, Address>,
    /// LlamaLend markets, by vault.
    pub vaults: BTreeMap<Address, Market>,
}

#[derive(Debug, Clone, Default)]
pub struct Registry {
    pub chains: BTreeMap<u64, ChainRegistry>,
}

fn addr(v: &Value) -> Option<Address> {
    v.as_str()
        .and_then(|s| s.parse::<Address>().ok())
        .filter(|a| !a.is_zero())
}

fn addrs(v: &Value) -> Vec<Address> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| addr(c).or_else(|| addr(&c["address"])))
        .collect()
}

impl Registry {
    /// Reads `CURVE_API_POOLS` and `CURVE_API_LENDING`.
    pub fn from_env() -> anyhow::Result<Self> {
        let mut r = Registry::default();
        for (var, lending) in [("CURVE_API_POOLS", false), ("CURVE_API_LENDING", true)] {
            for path in std::env::var(var)
                .unwrap_or_default()
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let text = std::fs::read_to_string(path)
                    .map_err(|e| anyhow::anyhow!("{var}: {path}: {e}"))?;
                let v: Value = serde_json::from_str(&text)
                    .map_err(|e| anyhow::anyhow!("{var}: {path}: {e}"))?;
                let n = if lending {
                    r.load_lending(&v)
                } else {
                    r.load_pools(&v)
                };
                anyhow::ensure!(n > 0, "{var}: {path} has no entries for a supported chain");
            }
        }
        Ok(r)
    }

    /// Loads a `getPools` response. Returns how many pools were added.
    pub fn load_pools(&mut self, v: &Value) -> usize {
        let mut n = 0;
        for p in v["data"]["poolData"].as_array().into_iter().flatten() {
            let Some(chain) = p["blockchainId"].as_str().and_then(addresses::chain_of_api) else {
                continue;
            };
            let Some(address) = addr(&p["address"]) else {
                continue;
            };
            let pool = Pool {
                address,
                lp_token: addr(&p["lpTokenAddress"]).unwrap_or(address),
                gauge: addr(&p["gaugeAddress"]),
                coins: addrs(&p["coinsAddresses"]),
                underlying: addrs(&p["underlyingCoins"]),
                base_pool: addr(&p["basePoolAddress"]),
                zap: addr(&p["zapAddress"]),
            };
            let c = self.chains.entry(chain).or_default();
            c.by_lp.insert(pool.lp_token, address);
            if let Some(g) = pool.gauge {
                c.gauges.insert(g, pool.lp_token);
            }
            c.pools.insert(address, pool);
            n += 1;
        }
        n
    }

    /// Loads a `getLendingVaults` response. Returns how many markets were added.
    pub fn load_lending(&mut self, v: &Value) -> usize {
        let mut n = 0;
        for m in v["data"]["lendingVaultData"].as_array().into_iter().flatten() {
            let Some(chain) = m["blockchainId"].as_str().and_then(addresses::chain_of_api) else {
                continue;
            };
            let (Some(vault), Some(controller), Some(amm), Some(borrowed), Some(collateral)) = (
                addr(&m["address"]),
                addr(&m["controllerAddress"]),
                addr(&m["ammAddress"]),
                addr(&m["assets"]["borrowed"]["address"]),
                addr(&m["assets"]["collateral"]["address"]),
            ) else {
                continue;
            };
            let c = self.chains.entry(chain).or_default();
            if let Some(g) = addr(&m["gaugeAddress"]) {
                c.gauges.insert(g, vault);
            }
            c.vaults.insert(
                vault,
                Market {
                    controller,
                    amm,
                    collateral,
                    borrowed,
                    vault: Some(vault),
                },
            );
            n += 1;
        }
        n
    }

    pub fn chain(&self, chain_id: u64) -> Option<&ChainRegistry> {
        self.chains.get(&chain_id)
    }
}
