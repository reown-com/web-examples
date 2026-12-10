//! Uniswap: the reference policy.
//!
//! What app.uniswap.org asks a wallet for, and how each is checked:
//!
//! | Request | Decoder | Rules |
//! |---|---|---|
//! | Universal Router `execute` (swaps v2/v3/v4, wrap/unwrap, Permit2 permits and pulls, fees, v3→v4 migration) | [`universal_router`] | allowlisted router per chain; every command decoded, unknown refused; recipients are you, the router, or pools derived from the path; fees only to configured recipients within a cap; deadline window |
//! | v3 NonfungiblePositionManager (mint, increase, decrease, collect, burn, multicall, refund/unwrap/sweep) | [`positions`] | positions minted to you; collected and swept tokens to you; pools derived from the tokens |
//! | v4 PositionManager (`modifyLiquidities`, `multicall`, `initializePool`, Permit2 forwarders) | [`positions`], [`v4`] | owner and take recipients are you; caps from the liquidity actions |
//! | ERC-20 `approve` | shared [`crate::filters::tokens`] | spender is Permit2 or the v3 position manager |
//! | Permit2 `approve`, `lockdown`, `invalidateNonces` | shared | spender is a router or the v4 position manager |
//! | WETH `deposit` / `withdraw` | shared | the chain's wrapped native token only |
//! | Permit2 `PermitSingle` / `PermitBatch` (EIP-712) | shared [`crate::filters::typed_data`] | spender is a router or the v4 position manager; expiration ≤ 30 days; signature deadline ≤ 1 hour |
//! | UniswapX order (`PermitWitnessTransferFrom`, EIP-712) | [`uniswapx`] | reactor allowlisted per chain; swapper is you; outputs to you (fees capped); input matches the permit; deadline ≤ 1 hour |
//! | Position NFT `Permit` (EIP-712) | here | spender is a Uniswap router or position manager |
//!
//! Every transaction is simulated; see `evaluate`. Configuration:
//! - `UNISWAP_FEE_RECIPIENTS`: addresses the interface fee may go to (Uniswap's routing API
//!   returns them as `portionRecipient`); empty means no fee is ever signed.
//! - `UNISWAP_MAX_FEE_BPS`: the largest fee share, default 25 (0.25%).
//! - `UNISWAP_ALLOWED_HOOKS`: v4 hook contracts allowed to receive value (hooks that take fees).

pub mod addresses;
pub mod pools;
pub mod positions;
pub mod universal_router;
pub mod uniswapx;
pub mod v4;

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
    addresses::Deployment,
    alloy::primitives::{Address, U256},
    std::{collections::BTreeSet, str::FromStr, sync::Arc},
};

/// Longest a Universal Router or position manager `deadline` may be ahead. The interface's
/// default is 30 minutes; its setting allows up to 3 days.
pub const MAX_TX_DEADLINE: u64 = 3 * 24 * 3600;
/// Permit2 allowance windows the interface uses: 30 days and 30 minutes, with slack.
pub const PERMIT2_LIMITS: AllowanceLimits = AllowanceLimits { max_expiration: 31 * 24 * 3600, max_sig_deadline: 3600 };
/// Longest a UniswapX order or NFT permit may stay valid.
pub const MAX_ORDER_DEADLINE: u64 = 3600;

#[derive(Debug, Clone, Default)]
pub struct FeeConfig {
    pub recipients: BTreeSet<Address>,
    pub max_bps: u32,
}

pub struct Uniswap {
    pub fees: FeeConfig,
    pub allowed_hooks: BTreeSet<Address>,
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

pub fn policy() -> anyhow::Result<Arc<dyn AppPolicy>> {
    let max_bps = std::env::var("UNISWAP_MAX_FEE_BPS").ok().map(|v| v.parse()).transpose()?.unwrap_or(25);
    anyhow::ensure!(max_bps <= 100, "UNISWAP_MAX_FEE_BPS above 1% is refused");
    Ok(Arc::new(Uniswap {
        fees: FeeConfig { recipients: env_addresses("UNISWAP_FEE_RECIPIENTS")?, max_bps },
        allowed_hooks: env_addresses("UNISWAP_ALLOWED_HOOKS")?,
    }))
}

fn reject(code: &'static str, msg: impl Into<String>) -> Rejection {
    Rejection::new(code, msg)
}

/// What the decoders accumulate over one request.
pub struct Plan<'a> {
    pub d: &'a Deployment,
    pub account: Address,
    pub now: u64,
    pub fees: &'a FeeConfig,
    pub insp: Inspection,
    /// Pools the calldata names (derived from paths and pool keys).
    pub pools: BTreeSet<Address>,
    /// Recipients that must turn out to be one of `pools`, checked after all calls are decoded
    /// (a mixed route sends a v3 hop's output straight into the next v2 pair).
    pub pool_recipients: Vec<(Address, &'static str)>,
    /// Position increases whose tokens only the simulation reveals: `(amount0Max, amount1Max)`.
    pub deferred_position_caps: Vec<(U256, U256)>,
}

impl<'a> Plan<'a> {
    pub fn new(d: &'a Deployment, req: &Request, fees: &'a FeeConfig) -> Self {
        let mut insp = Inspection { simulate: true, ..Default::default() };
        // Contracts a Uniswap request may legitimately move value into.
        insp.expect.counterparties.extend([d.v4_pool_manager, d.wrapped_native]);
        // Approvals a Uniswap request may legitimately grant (some tokens emit `Approval` when
        // Permit2 or a position manager pulls them).
        insp.expect.spenders.extend(d.app_contracts());
        Self {
            d,
            account: req.account,
            now: req.now,
            fees,
            insp,
            pools: BTreeSet::new(),
            pool_recipients: Vec::new(),
            deferred_position_caps: Vec::new(),
        }
    }

    pub fn note(&mut self, s: impl Into<String>) {
        self.insp.note(s);
    }

    pub fn expect(&mut self) -> &mut Expectations {
        &mut self.insp.expect
    }

    /// Allow the user to spend up to `cap` of `currency` (the zero address is native).
    pub fn spend(&mut self, currency: Address, cap: U256) {
        let asset = if currency == Address::ZERO { Asset::Native } else { Asset::Erc20 { token: currency } };
        self.insp.expect.allow_outflow(asset, cap);
    }

    /// A fee of `bps` to `recipient`, which must be a configured fee recipient.
    pub fn fee(&mut self, recipient: Address, bps: U256) -> Verdict {
        if !self.fees.recipients.contains(&recipient) {
            return Err(reject(codes::RECIPIENT, format!("fee recipient {recipient} isn't one of Uniswap's")));
        }
        if bps > U256::from(self.fees.max_bps) {
            return Err(reject(codes::UNEXPECTED_FLOW, format!("a fee of {bps} bps is above the {} bps cap", self.fees.max_bps)));
        }
        self.insp.expect.fee_recipients.insert(recipient, self.fees.max_bps);
        self.note(format!("fee of {bps} bps to {recipient}"));
        Ok(())
    }

    /// A pool the calldata names: value may flow into it.
    pub fn pool(&mut self, pool: Address) {
        self.pools.insert(pool);
        self.insp.expect.counterparties.insert(pool);
    }

    fn finish(mut self) -> Result<Inspection, Rejection> {
        for (r, what) in std::mem::take(&mut self.pool_recipients) {
            if !self.pools.contains(&r) {
                return Err(reject(codes::RECIPIENT, format!("{what} {r} is neither you, the router, nor a pool on the route")));
            }
        }
        if !self.deferred_position_caps.is_empty() {
            let caps: Vec<_> = self.deferred_position_caps.iter().map(|(a, b)| [a.to_string(), b.to_string()]).collect();
            self.insp.app_data = serde_json::json!({ "deferred_position_caps": caps });
        }
        Ok(self.insp)
    }
}

impl Uniswap {
    fn inspect_call(&self, plan: &mut Plan<'_>, call: &Call) -> Verdict {
        let d = plan.d;
        if let Some(version) = d.router_version(call.to) {
            return universal_router::inspect(plan, call, version);
        }
        if call.to == d.v3_position_manager {
            return positions::inspect_v3(plan, call);
        }
        if call.to == d.v4_position_manager {
            return positions::inspect_v4(plan, call, &self.allowed_hooks);
        }
        if let Some(w) = tokens::decode_wrap(call, d.wrapped_native) {
            match w {
                Wrap::Deposit(v) => {
                    plan.spend(Address::ZERO, v);
                    plan.note(format!("wrap {v} wei"));
                }
                Wrap::Withdraw(v) => {
                    plan.spend(d.wrapped_native, v);
                    plan.note(format!("unwrap {v} wei"));
                }
            }
            return Ok(());
        }
        if tokens::is_permit2_revocation(call) {
            plan.note("revoke Permit2 allowances");
            return filters::no_value(call);
        }
        // Approvals: ERC-20 approve to Permit2 (swaps, v4 positions) or the v3 position manager;
        // Permit2 approve to a router or the v4 position manager; position NFTs for-all to a
        // router (v3→v4 migration).
        let spenders: BTreeSet<Address> = if call.to == PERMIT2 {
            d.routers().chain([d.v4_position_manager]).collect()
        } else if call.to == d.v4_position_manager || call.to == d.v3_position_manager {
            d.routers().collect()
        } else {
            [PERMIT2, d.v3_position_manager].into()
        };
        match tokens::check_approval(call, &spenders)? {
            Some(a) => {
                plan.note(format!("approve {} for {:?}", a.spender(), a));
                Ok(())
            }
            None => Err(reject(codes::CONTRACT, format!("{} isn't a Uniswap contract, and the call isn't an approval", call.to))),
        }
    }

    fn inspect_typed_data(&self, d: &Deployment, req: &Request, td: &TypedDataRequest) -> Result<Inspection, Rejection> {
        let mut insp = Inspection::default();
        // Permit2: allowances for routers / the v4 position manager, or UniswapX orders.
        if let Some(msg) = typed_data::permit2(td)? {
            typed_data::check_domain(td, req.chain_id, &[PERMIT2])?;
            match &msg {
                typed_data::Permit2Message::Allowance { spender, .. } => {
                    let spenders: Vec<Address> = d.routers().chain([d.v4_position_manager]).collect();
                    typed_data::check_permit2_allowance(&msg, req.now, &spenders, &PERMIT2_LIMITS)?;
                    insp.note(format!("Permit2 allowance for {spender}"));
                }
                typed_data::Permit2Message::Transfer { .. } => {
                    uniswapx::check_order(d, req, &msg, &self.fees)?;
                    insp.note("UniswapX order");
                }
            }
            return Ok(insp);
        }
        // Position NFT permits (v3→v4 migration through the router).
        let vc = td.verifying_contract();
        if td.primary_type() == "Permit" && (vc == Some(d.v3_position_manager) || vc == Some(d.v4_position_manager)) {
            typed_data::check_domain(td, req.chain_id, &[d.v3_position_manager, d.v4_position_manager])?;
            let m = td.message();
            let spender = typed_data::field_address(m, "spender")?;
            let allowed: Vec<Address> = d.routers().chain([d.v4_position_manager]).collect();
            if !allowed.contains(&spender) {
                return Err(reject(codes::APPROVAL, format!("position permit for {spender}, which isn't a Uniswap contract")));
            }
            filters::deadline(req.now, typed_data::field_u256(m, "deadline")?, MAX_ORDER_DEADLINE, "permit deadline")?;
            insp.note(format!("position permit for {spender}"));
            return Ok(insp);
        }
        Err(reject(codes::TYPED_DATA, format!("Uniswap never asks to sign {} for {:?}", td.primary_type(), vc)))
    }
}

impl AppPolicy for Uniswap {
    fn id(&self) -> &'static str {
        "uniswap"
    }

    fn chains(&self) -> Vec<u64> {
        addresses::CHAINS.to_vec()
    }

    fn inspect(&self, req: &Request) -> Result<Inspection, Rejection> {
        let d = addresses::deployment(req.chain_id).ok_or_else(|| reject(codes::CHAIN, "no Uniswap deployment"))?;
        match &req.action {
            Action::Transactions { calls } => {
                let mut plan = Plan::new(&d, req, &self.fees);
                plan.insp.expect.counterparties.extend(self.allowed_hooks.iter().copied());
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
        let d = addresses::deployment(req.chain_id).ok_or_else(|| reject(codes::CHAIN, "no Uniswap deployment"))?;
        let mut expect = insp.expect.clone();
        if let Some(caps) = insp.app_data.get("deferred_position_caps").and_then(|c| c.as_array()) {
            // Adding to an existing v3 position: its pool and tokens are only known now. The
            // pool must be a genuine Uniswap pool for the tokens involved, and each token the
            // user pays is capped by the largest amount the calls allow.
            expect.counterparties.extend(pools::candidate_pools(&d, &sim.tokens()));
            let cap = caps
                .iter()
                .flat_map(|p| p.as_array().into_iter().flatten())
                .filter_map(|v| v.as_str().and_then(|s| U256::from_str(s).ok()))
                .fold(U256::ZERO, |a, b| a.saturating_add(b));
            for token in sim.tokens() {
                expect.max_outflow.entry(Asset::Erc20 { token }).or_insert(cap);
            }
        }
        flows::check(req.account, &expect, sim)
    }
}

#[cfg(test)]
mod tests;
