//! 1inch: what app.1inch.io asks a wallet for, and how each is checked.
//!
//! | Request | Decoder | Rules |
//! |---|---|---|
//! | Classic swap: router v6 `swap` (generic executor route) | [`router`] | `dstReceiver` is you; executor allowlisted if `ONEINCH_EXECUTORS` is set; you lose at most `amount`; you receive at least `minReturnAmount`; everyone else who gains value is a venue that also pays out (pools, market makers); the router and executor keep at most dust (0.1% of what moved) |
//! | Classic swap: `unoswap*` / `ethUnoswap*` (+`To`) through Uniswap v2/v3-style and Curve pools | [`router`] | recipient is you; pools named in the calldata, each must pay out in the simulation; you receive at least `minReturn` |
//! | Classic swap: `clipperSwap(To)` | [`router`] | recipient is you; quote not expired; you receive `outputAmount` |
//! | `permitAndCall(permit, swap)` | [`router`] | the permit is yours and for the router; then the swap rules |
//! | Cancel orders: `cancelOrder(s)`, `bitsInvalidateForOrder`, `increaseEpoch`, `advanceEpoch` | [`router`] | no value (they only touch the sender's own orders) |
//! | Limit order / Fusion / Fusion+ order (EIP-712 `Order`) | [`orders`] | router domain; maker is you; receiver is you (or, opt-in, a 1inch fee extension); bounded expiry; no pre-interaction; Fusion / Fusion+ only while `ONEINCH_SIGN_EXTENSION_ORDERS` |
//! | Fusion order selling ETH: `NativeOrderFactory.create(order)` | [`orders`] | same order rules; `value == makingAmount`; maker asset is the wrapped native token |
//! | ERC-20 `approve` / `increaseAllowance` | shared [`crate::filters::tokens`] | spender is the router or Permit2 |
//! | Permit2 `approve`, `PermitSingle` / `PermitBatch` (EIP-712) | shared | spender is the router; bounded expiry |
//! | EIP-2612 / DAI `Permit` (EIP-712) | shared | owner is you; spender is the router; deadline within 7 days |
//! | WETH `deposit` / `withdraw`, Permit2 revocations | shared | the chain's wrapped native token |
//!
//! Every transaction is simulated; see `evaluate`. Configuration:
//! - `ONEINCH_EXECUTORS`: aggregation executors the generic `swap` may call. 1inch doesn't publish
//!   them; empty means any executor, with the simulation checks only (see the guarantees).
//! - `ONEINCH_FEE_RECIPIENTS`, `ONEINCH_MAX_FEE_BPS` (default 100): integrator fee addresses a
//!   classic swap may pay, and the cap. Empty means no fee is ever signed.
//! - `ONEINCH_SIGN_EXTENSION_ORDERS` (default `true`): sign Fusion and Fusion+ orders, whose
//!   auction, fees and (Fusion+) destination are in an extension the signature doesn't show.
//! - `ONEINCH_ALLOW_HIDDEN_RECEIVER` (default `false`): sign Fusion orders whose `receiver` is
//!   1inch's settlement or fee extension (orders with fees), where the real receiver is in the
//!   extension.

pub mod addresses;
pub mod orders;
pub mod router;

use {
    crate::{
        chains::PERMIT2,
        filters::{
            self, flows,
            tokens::{self, Wrap},
            typed_data::{self, AllowanceLimits},
        },
        policy::{AppPolicy, Expectations, Inspection, Rejection, Verdict, codes},
        request::{Action, Call, Request, TypedDataRequest},
        simulate::{Asset, SimulationResult},
    },
    addresses::{Deployment, NATIVE_ORDER_FACTORY},
    alloy::{
        primitives::{Address, U256},
        sol_types::SolCall,
    },
    serde::{Deserialize, Serialize},
    std::{collections::BTreeSet, str::FromStr, sync::Arc},
};

/// Permit2 allowances for the router: at most 31 days, signature usable for a day (a Fusion
/// order's permit is used when the order is filled).
pub const PERMIT2_LIMITS: AllowanceLimits = AllowanceLimits {
    max_expiration: 31 * 24 * 3600,
    max_sig_deadline: 24 * 3600,
};
/// The share of an asset moved through a swap that the router or executor may keep: 1inch's
/// executors keep small leftovers of the tokens they route (gas optimisation).
pub const DUST_BPS: u64 = 10;
/// Longest an EIP-2612 / DAI permit for the router may be ahead.
pub const MAX_PERMIT_DEADLINE: u64 = router::MAX_PERMIT_DEADLINE;

#[derive(Debug, Clone)]
pub struct Config {
    pub executors: BTreeSet<Address>,
    pub fee_recipients: BTreeSet<Address>,
    pub max_fee_bps: u32,
    pub sign_extension_orders: bool,
    pub allow_hidden_receiver: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            executors: BTreeSet::new(),
            fee_recipients: BTreeSet::new(),
            max_fee_bps: 100,
            sign_extension_orders: true,
            allow_hidden_receiver: false,
        }
    }
}

pub struct OneInch {
    pub cfg: Config,
}

fn env_addresses(k: &str) -> anyhow::Result<BTreeSet<Address>> {
    std::env::var(k)
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| Address::from_str(s).map_err(|e| anyhow::anyhow!("{k}: {s}: {e}")))
        .collect()
}

fn env_bool(k: &str, default: bool) -> anyhow::Result<bool> {
    match std::env::var(k).ok().as_deref().map(str::trim) {
        None | Some("") => Ok(default),
        Some("1" | "true") => Ok(true),
        Some("0" | "false") => Ok(false),
        Some(other) => anyhow::bail!("{k}: expected true or false, got {other}"),
    }
}

pub fn policy() -> anyhow::Result<Arc<dyn AppPolicy>> {
    let max_fee_bps = std::env::var("ONEINCH_MAX_FEE_BPS")
        .ok()
        .map(|v| v.parse())
        .transpose()?
        .unwrap_or(100);
    anyhow::ensure!(max_fee_bps <= 300, "ONEINCH_MAX_FEE_BPS above 3% is refused");
    Ok(Arc::new(OneInch {
        cfg: Config {
            executors: env_addresses("ONEINCH_EXECUTORS")?,
            fee_recipients: env_addresses("ONEINCH_FEE_RECIPIENTS")?,
            max_fee_bps,
            sign_extension_orders: env_bool("ONEINCH_SIGN_EXTENSION_ORDERS", true)?,
            allow_hidden_receiver: env_bool("ONEINCH_ALLOW_HIDDEN_RECEIVER", false)?,
        },
    }))
}

fn reject(code: &'static str, msg: impl Into<String>) -> Rejection {
    Rejection::new(code, msg)
}

/// Something the user must receive, checked against the simulation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Receive {
    /// At least `min` of `asset`.
    Asset { asset: Asset, min: U256 },
    /// At least `min` of some asset (unoswap: the output token is the last pool's, not in the
    /// calldata).
    Any { min: U256 },
}

/// Facts `inspect` hands to `evaluate` (in `Inspection.app_data`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Checks {
    /// Pools named in the calldata: they may gain value only if they also pay something out.
    pub pools: BTreeSet<Address>,
    /// The router and executors: they may keep dust ([`DUST_BPS`] of what moved).
    pub dust_ok: BTreeSet<Address>,
    /// A generic swap: any venue (an address that gains one asset and pays out another) may take
    /// part, since the executor's route isn't in the calldata.
    pub any_venue: bool,
    /// Contracts created by the bundle (a native order's clone) may hold value.
    pub created_ok: bool,
    pub receives: Vec<Receive>,
}

/// What the decoders accumulate over one request.
pub struct Plan<'a> {
    pub d: Deployment,
    pub account: Address,
    pub now: u64,
    pub cfg: &'a Config,
    pub insp: Inspection,
    pub checks: Checks,
}

impl<'a> Plan<'a> {
    fn new(d: Deployment, req: &Request, cfg: &'a Config) -> Self {
        let mut insp = Inspection {
            simulate: true,
            ..Default::default()
        };
        // Wrapping and unwrapping move ETH into and out of the wrapped native token.
        insp.expect.counterparties.insert(d.wrapped_native);
        // Some tokens emit `Approval` when the router or Permit2 pulls them.
        insp.expect.spenders.extend([d.router, PERMIT2]);
        for r in &cfg.fee_recipients {
            insp.expect.fee_recipients.insert(*r, cfg.max_fee_bps);
        }
        Self {
            d,
            account: req.account,
            now: req.now,
            cfg,
            insp,
            checks: Checks::default(),
        }
    }

    pub fn note(&mut self, s: impl Into<String>) {
        self.insp.note(s);
    }

    pub fn expect(&mut self) -> &mut Expectations {
        &mut self.insp.expect
    }

    pub fn spend(&mut self, asset: Asset, cap: U256) {
        self.insp.expect.allow_outflow(asset, cap);
    }

    fn finish(mut self) -> Result<Inspection, Rejection> {
        self.insp.app_data = serde_json::to_value(&self.checks)
            .map_err(|e| reject(codes::MALFORMED, format!("inspection data: {e}")))?;
        Ok(self.insp)
    }
}

impl OneInch {
    fn inspect_call(&self, plan: &mut Plan<'_>, call: &Call) -> Verdict {
        let d = plan.d;
        if call.to == d.router {
            return router::inspect(plan, call);
        }
        if call.to == NATIVE_ORDER_FACTORY {
            filters::selector(call, &[orders::INativeOrderFactory::createCall::SELECTOR])?;
            let c = orders::INativeOrderFactory::createCall::abi_decode(&call.data)
                .map_err(|e| reject(codes::MALFORMED, format!("NativeOrderFactory.create: {e}")))?;
            let o = orders::OrderInfo::from(&c.makerOrder);
            let kind = orders::check(&o, plan.account, plan.now, plan.cfg)?;
            orders::check_native(&o, call.value, d.wrapped_native)?;
            plan.spend(Asset::Native, call.value);
            // The factory clones a per-order maker that wraps the ETH and approves the router.
            plan.checks.created_ok = true;
            plan.note(format!("{kind:?} order selling {} wei of the native token", call.value));
            return Ok(());
        }
        if let Some(w) = tokens::decode_wrap(call, d.wrapped_native) {
            match w {
                Wrap::Deposit(v) => {
                    plan.spend(Asset::Native, v);
                    plan.note(format!("wrap {v} wei"));
                }
                Wrap::Withdraw(v) => {
                    plan.spend(Asset::Erc20 { token: d.wrapped_native }, v);
                    plan.note(format!("unwrap {v} wei"));
                }
            }
            return Ok(());
        }
        if tokens::is_permit2_revocation(call) {
            plan.note("revoke Permit2 allowances");
            return filters::no_value(call);
        }
        // ERC-20 approvals go to the router (classic swaps, orders) or to Permit2; Permit2
        // allowances go to the router.
        let spenders: BTreeSet<Address> = if call.to == PERMIT2 {
            [d.router].into()
        } else {
            [d.router, PERMIT2].into()
        };
        match tokens::check_approval(call, &spenders)? {
            Some(a) => {
                plan.note(format!("approve {} ({a:?})", a.spender()));
                Ok(())
            }
            None => Err(reject(
                codes::CONTRACT,
                format!("{} isn't a 1inch contract, and the call isn't an approval", call.to),
            )),
        }
    }

    fn inspect_typed_data(&self, d: &Deployment, req: &Request, td: &TypedDataRequest) -> Result<Inspection, Rejection> {
        let mut insp = Inspection::default();
        if let Some(order) = orders::from_typed_data(td)? {
            typed_data::check_domain(td, req.chain_id, &[d.router])?;
            let kind = orders::check(&order, req.account, req.now, &self.cfg)?;
            insp.note(format!(
                "{kind:?} order: {} of {} for at least {} of {}",
                order.making_amount, order.maker_asset, order.taking_amount, order.taker_asset
            ));
            return Ok(insp);
        }
        if let Some(msg) = typed_data::permit2(td)? {
            typed_data::check_domain(td, req.chain_id, &[PERMIT2])?;
            if !matches!(msg, typed_data::Permit2Message::Allowance { .. }) {
                return Err(reject(codes::TYPED_DATA, "1inch never asks for a Permit2 transfer signature"));
            }
            typed_data::check_permit2_allowance(&msg, req.now, &[d.router], &PERMIT2_LIMITS)?;
            insp.note("Permit2 allowance for the 1inch router");
            return Ok(insp);
        }
        if let Some(p) = typed_data::erc20_permit(td)? {
            // The domain is the token's own: the chain must match.
            typed_data::check_domain(td, req.chain_id, &[p.token])?;
            typed_data::check_erc20_permit(&p, req.account, req.now, &[d.router], MAX_PERMIT_DEADLINE)?;
            insp.note(format!("permit for the 1inch router on {}", p.token));
            return Ok(insp);
        }
        Err(reject(
            codes::TYPED_DATA,
            format!("1inch never asks to sign {} for {:?}", td.primary_type(), td.verifying_contract()),
        ))
    }
}

/// Most the router or an executor may keep of `asset`: [`DUST_BPS`] of all of it that moved
/// in the bundle (what every account gained), and at least one unit.
fn dust_allowance(sim: &SimulationResult, asset: Asset) -> U256 {
    let moved = sim
        .gainers()
        .filter(|(_, a, _)| *a == asset)
        .fold(U256::ZERO, |acc, (_, _, g)| acc.saturating_add(g.unsigned_abs()));
    (moved * U256::from(DUST_BPS) / U256::from(10_000)).max(U256::from(1))
}

/// Whether `who` both gains and loses something in the simulation: a pool or a market maker
/// trading with the route, rather than a sink that only takes.
fn is_venue(sim: &SimulationResult, who: Address) -> bool {
    sim.deltas
        .get(&who)
        .is_some_and(|m| m.values().any(|d| d.is_negative()) && m.values().any(|d| d.is_positive()))
}

impl AppPolicy for OneInch {
    fn id(&self) -> &'static str {
        "oneinch"
    }

    fn chains(&self) -> Vec<u64> {
        addresses::CHAINS.to_vec()
    }

    fn inspect(&self, req: &Request) -> Result<Inspection, Rejection> {
        let d = addresses::deployment(req.chain_id).ok_or_else(|| reject(codes::CHAIN, "no 1inch deployment"))?;
        match &req.action {
            Action::Transactions { calls } => {
                let mut plan = Plan::new(d, req, &self.cfg);
                for call in calls {
                    self.inspect_call(&mut plan, call)?;
                }
                plan.finish()
            }
            Action::TypedData(td) => self.inspect_typed_data(&d, req, td),
            _ => Err(reject(codes::UNSUPPORTED, "not a transaction or typed data")),
        }
    }

    fn evaluate(&self, req: &Request, insp: &Inspection, sim: &SimulationResult) -> Verdict {
        let checks: Checks = if insp.app_data.is_null() {
            Checks::default()
        } else {
            serde_json::from_value(insp.app_data.clone())
                .map_err(|e| reject(codes::MALFORMED, format!("inspection data: {e}")))?
        };
        let mut expect = insp.expect.clone();
        if checks.created_ok {
            expect.counterparties.extend(sim.created.iter().copied());
        }
        if sim.success {
            for (who, asset, gain) in sim.gainers() {
                if who == req.account || expect.counterparties.contains(&who) {
                    continue;
                }
                if let Some(bps) = expect.fee_recipients.get(&who).copied() {
                    // A fee taken from what you pay (1inch integrator fees are taken from the
                    // input) is capped against what you pay; a fee taken from what you receive
                    // is left to the shared check.
                    let paid = sim.delta(req.account, asset);
                    if paid.is_negative() {
                        let fee = gain.unsigned_abs();
                        if fee * U256::from(10_000) > paid.unsigned_abs() * U256::from(bps) + U256::from(10_000) {
                            return Err(reject(
                                codes::UNEXPECTED_FLOW,
                                format!("{who} takes {fee} of the {} {asset:?} you pay, more than {bps} bps", paid.unsigned_abs()),
                            ));
                        }
                        expect.counterparties.insert(who);
                    }
                    continue;
                }
                if checks.dust_ok.contains(&who) {
                    if gain.unsigned_abs() <= dust_allowance(sim, asset) {
                        continue;
                    }
                    return Err(reject(
                        codes::UNEXPECTED_FLOW,
                        format!("{who} would keep {gain} of {asset:?}: funds left in a router or executor can be taken by anyone"),
                    ));
                }
                let venue = is_venue(sim, who);
                if checks.pools.contains(&who) {
                    if !venue {
                        return Err(reject(
                            codes::UNEXPECTED_FLOW,
                            format!("pool {who} takes {gain} of {asset:?} and pays nothing out"),
                        ));
                    }
                    expect.counterparties.insert(who);
                    continue;
                }
                if checks.any_venue && venue {
                    expect.counterparties.insert(who);
                }
                // Anything else is refused by the shared flow check below.
            }
            // What you must receive.
            for r in &checks.receives {
                let ok = match r {
                    Receive::Asset { asset, min } => {
                        let got = sim.delta(req.account, *asset);
                        got.is_positive() && got.unsigned_abs() >= *min
                    }
                    Receive::Any { min } => sim
                        .deltas
                        .get(&req.account)
                        .is_some_and(|m| m.values().any(|d| d.is_positive() && d.unsigned_abs() >= *min)),
                };
                if !ok {
                    return Err(reject(codes::UNEXPECTED_FLOW, format!("you'd receive less than the swap promises ({r:?})")));
                }
            }
        }
        // Dust the router or executor kept is allowed above; the shared check must not count it.
        for who in &checks.dust_ok {
            expect.counterparties.insert(*who);
        }
        flows::check(req.account, &expect, sim)
    }
}

#[cfg(test)]
mod tests;
