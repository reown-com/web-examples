//! Curve: what curve.finance asks a wallet for, and how each is checked.
//!
//! | Request | Decoder | Rules |
//! |---|---|---|
//! | Router NG `exchange` (swaps, up to 5 hops) | [`router`] | router allowlisted per chain; every hop through a pool, zap or LLAMMA from Curve's API, or a wrapper the router knows; hop coins match the pool's; receiver is you; input capped by `_amount`; you receive at least `_expected` of the last token |
//! | Pool `exchange` / `exchange_underlying`, `add_liquidity`, `remove_liquidity*` | [`pools`] | the pool is in Curve's API; every receiver argument is you; what you pay is capped per coin, from the pool's coin list; swaps pay you at least `min_dy` |
//! | `DepositAndStakeZap.deposit_and_stake` | [`pools`] | pool, LP token, gauge and coins are one pool's, as Curve's API lists it; amounts capped |
//! | Gauge `deposit`, `withdraw`, `claim_rewards`, `set_rewards_receiver` | [`dao`] | gauge in Curve's API; deposits and rewards for you |
//! | `Minter.mint` / `mint_many`, veCRV `create_lock` / `increase_amount` / `increase_unlock_time` / `withdraw`, fee distributor `claim`, `vote_for_gauge_weights` | [`dao`] | Ethereum's DAO contracts; lock at most 4 years; claims for you |
//! | crvUSD and LlamaLend controllers: `create_loan`, `borrow_more`, `add_collateral`, `remove_collateral`, `repay`, self-`liquidate` | [`lending`] | controller of a mint market or a LlamaLend market from Curve's API; for you; collateral and repayment capped; leverage (`*_extended`) and delegation refused |
//! | LlamaLend vaults and scrvUSD: `deposit`, `withdraw`, `redeem` | [`lending`] | vault known; receiver and owner are you |
//! | ERC-20 `approve` | shared [`crate::filters::tokens`] | spender is one of the contracts above |
//!
//! Every transaction is simulated; see `evaluate`. Typed data and `personal_sign` are refused:
//! curve.finance asks for neither. Configuration (see [`registry`]): `CURVE_API_POOLS`,
//! `CURVE_API_LENDING`.

pub mod addresses;
pub mod dao;
pub mod lending;
pub mod pools;
pub mod registry;
pub mod router;

use {
    crate::{
        filters::{self, flows, tokens},
        policy::{AppPolicy, Inspection, Rejection, Verdict, codes},
        request::{Action, Call, Request},
        simulate::{Asset, SimulationResult},
    },
    addresses::{Core, Market, NATIVE},
    alloy::primitives::{Address, I256, U256},
    registry::{ChainRegistry, Registry},
    serde::{Deserialize, Serialize},
    std::{collections::BTreeSet, sync::Arc},
};

/// Gains up to this many base units that a router or zap may keep: rebasing tokens (stETH) lose
/// a wei or two to rounding on every transfer.
pub const DUST: u64 = 10;

pub struct Curve {
    pub registry: Registry,
}

pub fn policy() -> anyhow::Result<Arc<dyn AppPolicy>> {
    Ok(Arc::new(Curve {
        registry: Registry::from_env()?,
    }))
}

pub(crate) fn reject(code: &'static str, msg: impl Into<String>) -> Rejection {
    Rejection::new(code, msg)
}

/// What a coin address means as an asset ([`NATIVE`] is the chain's coin).
pub fn asset(coin: Address) -> Asset {
    if coin == NATIVE {
        Asset::Native
    } else {
        Asset::Erc20 { token: coin }
    }
}

/// "The user must gain at least `amount` of one of `assets`", checked after simulation.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MinGain {
    pub assets: Vec<Asset>,
    pub amount: U256,
    pub what: String,
}

/// What `inspect` hands `evaluate`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AppData {
    #[serde(default)]
    pub min_gains: Vec<MinGain>,
    /// Routers and zaps that may keep [`DUST`] (and nothing more).
    #[serde(default)]
    pub dust_transit: BTreeSet<Address>,
}

/// What the decoders accumulate over one request.
pub struct Plan<'a> {
    pub core: &'a Core,
    pub reg: &'a ChainRegistry,
    pub account: Address,
    pub now: u64,
    pub insp: Inspection,
    pub data: AppData,
}

impl<'a> Plan<'a> {
    pub fn note(&mut self, s: impl Into<String>) {
        self.insp.note(s);
    }

    /// The user may pay up to `cap` of `coin`.
    pub fn spend(&mut self, coin: Address, cap: U256) {
        self.insp.expect.allow_outflow(asset(coin), cap);
    }

    pub fn counterparty(&mut self, a: Address) {
        if !a.is_zero() {
            self.insp.expect.counterparties.insert(a);
        }
    }

    /// A router or zap: it must end with nothing of the user's, beyond dust.
    pub fn transit(&mut self, a: Address) {
        self.insp.expect.transit.insert(a);
        self.data.dust_transit.insert(a);
    }

    /// The user must gain at least `amount` of `coin` (ETH and the wrapped native token count as
    /// one: pools pay either, depending on `use_eth`).
    pub fn min_gain(&mut self, coin: Address, amount: U256, what: &str) {
        if amount.is_zero() {
            return;
        }
        let mut assets = vec![asset(coin)];
        if coin == NATIVE {
            assets.push(asset(self.core.wrapped_native));
        } else if coin == self.core.wrapped_native {
            assets.push(Asset::Native);
        }
        self.data.min_gains.push(MinGain {
            assets,
            amount,
            what: what.into(),
        });
    }

    /// Every receiver-like argument must be the user.
    pub fn recipient(&self, r: Address, what: &str) -> Verdict {
        filters::recipient(self.account, r, &[], what)
    }

    /// The ETH a call sends must be backed by a native coin it pays with: at most `max`, which
    /// becomes the native outflow cap.
    pub fn native(&mut self, call: &Call, max: U256) -> Verdict {
        filters::value_at_most(call, max)?;
        if !call.value.is_zero() {
            self.spend(NATIVE, call.value);
        }
        Ok(())
    }

    /// Whether `coin` is the chain's native coin or its wrapped form.
    pub fn is_eth(&self, coin: Address) -> bool {
        coin == NATIVE || coin == self.core.wrapped_native
    }

    /// Every market whose controller users call: crvUSD mint markets and LlamaLend markets.
    pub fn market_by_controller(&self, controller: Address) -> Option<Market> {
        self.core
            .mint_markets
            .iter()
            .chain(self.reg.vaults.values())
            .find(|m| m.controller == controller)
            .copied()
    }

    /// Whether `a` is a LLAMMA of a known market (Router NG swaps through them).
    pub fn is_llamma(&self, a: Address) -> bool {
        self.core
            .mint_markets
            .iter()
            .chain(self.reg.vaults.values())
            .any(|m| m.amm == a)
    }

    /// Contracts the user may approve: what curve.finance asks approvals for.
    pub fn is_spender(&self, s: Address) -> bool {
        s == self.core.router
            || s == self.core.deposit_and_stake
            || self.reg.pools.contains_key(&s)
            || self.reg.pools.values().any(|p| p.zap == Some(s))
            || self.reg.gauges.contains_key(&s)
            || self.reg.vaults.contains_key(&s)
            || self.market_by_controller(s).is_some()
            || self
                .core
                .dao
                .is_some_and(|d| s == d.voting_escrow || s == d.scrvusd)
    }

    fn finish(mut self) -> Inspection {
        self.insp.app_data = serde_json::to_value(&self.data).unwrap_or_default();
        self.insp
    }
}

static EMPTY: std::sync::LazyLock<ChainRegistry> = std::sync::LazyLock::new(ChainRegistry::default);

impl Curve {
    fn inspect_call(&self, plan: &mut Plan<'_>, call: &Call) -> Verdict {
        let to = call.to;
        // Approvals first: pools, gauges and vaults are ERC-20 tokens too.
        if let Some(a) = tokens::decode_approval(call) {
            filters::no_value(call)?;
            if a.grants() && !plan.is_spender(a.spender()) {
                return Err(reject(
                    codes::APPROVAL,
                    format!("approval to {}, which isn't a Curve contract", a.spender()),
                ));
            }
            if matches!(a, tokens::TokenApproval::Permit2 { .. }) {
                return Err(reject(codes::APPROVAL, "curve.finance never uses Permit2"));
            }
            plan.insp.expect.spenders.insert(a.spender());
            plan.note(format!("approve {} on {to}", a.spender()));
            return Ok(());
        }
        // The contract called pulls the user's tokens: some tokens log that as an `Approval`
        // (the allowance going down).
        plan.insp.expect.spenders.insert(to);
        if to == plan.core.router {
            return router::inspect(plan, call);
        }
        if to == plan.core.deposit_and_stake {
            return pools::deposit_and_stake(plan, call);
        }
        if plan.reg.pools.contains_key(&to) {
            return pools::inspect(plan, call);
        }
        if plan.reg.gauges.contains_key(&to) {
            return dao::gauge(plan, call);
        }
        if let Some(d) = plan.core.dao {
            if to == d.minter
                || to == d.voting_escrow
                || to == d.gauge_controller
                || d.fee_distributors.contains(&to)
            {
                return dao::inspect(plan, &d, call);
            }
            if to == d.scrvusd {
                return lending::vault(plan, call, d.crvusd, &[]);
            }
        }
        if let Some(m) = plan.market_by_controller(to) {
            return lending::controller(plan, call, &m);
        }
        if let Some(m) = plan.reg.vaults.get(&to).copied() {
            return lending::vault(plan, call, m.borrowed, &[m.controller, m.amm]);
        }
        Err(reject(
            codes::CONTRACT,
            format!("{to} isn't a Curve contract curve.finance calls on this chain"),
        ))
    }
}

impl AppPolicy for Curve {
    fn id(&self) -> &'static str {
        "curve"
    }

    fn chains(&self) -> Vec<u64> {
        addresses::CHAINS.to_vec()
    }

    fn inspect(&self, req: &Request) -> Result<Inspection, Rejection> {
        let core = addresses::core(req.chain_id)
            .ok_or_else(|| reject(codes::CHAIN, "no Curve deployment on this chain"))?;
        let reg = self.registry.chain(req.chain_id).unwrap_or(&EMPTY);
        match &req.action {
            Action::Transactions { calls } => {
                let mut plan = Plan {
                    core: &core,
                    reg,
                    account: req.account,
                    now: req.now,
                    insp: Inspection {
                        simulate: true,
                        ..Default::default()
                    },
                    data: AppData::default(),
                };
                // Pools wrap and unwrap through the chain's WETH.
                plan.counterparty(core.wrapped_native);
                for call in calls {
                    self.inspect_call(&mut plan, call)?;
                }
                Ok(plan.finish())
            }
            Action::TypedData(td) => Err(reject(
                codes::TYPED_DATA,
                format!(
                    "curve.finance never asks to sign typed data ({})",
                    td.primary_type()
                ),
            )),
            _ => Err(reject(codes::UNSUPPORTED, "not a transaction")),
        }
    }

    fn evaluate(&self, req: &Request, insp: &Inspection, sim: &SimulationResult) -> Verdict {
        let data: AppData = serde_json::from_value(insp.app_data.clone()).unwrap_or_default();
        let mut sim = sim.clone();
        let dust = I256::try_from(DUST).expect("small");
        for t in &data.dust_transit {
            if let Some(m) = sim.deltas.get_mut(t) {
                m.retain(|_, d| !(d.is_positive() && *d <= dust));
            }
        }
        flows::check(req.account, &insp.expect, &sim)?;
        for g in &data.min_gains {
            let best = g
                .assets
                .iter()
                .map(|a| sim.delta(req.account, *a))
                .max()
                .unwrap_or(I256::ZERO);
            if !best.is_positive() || best.unsigned_abs() < g.amount {
                return Err(reject(
                    codes::UNEXPECTED_FLOW,
                    format!(
                        "{}: you'd receive {best}, less than the {} the call promises",
                        g.what, g.amount
                    ),
                ));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
