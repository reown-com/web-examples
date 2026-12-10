//! Compound III (app.compound.finance): Comet markets, the Bulker and rewards.
//!
//! What the interface asks a wallet for, and how each is checked:
//!
//! | Request | Rules |
//! |---|---|
//! | Comet `supply`, `supplyTo`, `withdraw`, `withdrawTo` (base: lend / repay / borrow; collateral: add / remove) | a listed Comet; destination and recipient are you; you pay at most `amount` |
//! | Comet `allow`, `approve` (manager) | only the chain's Bulker may be allowed; revoking always passes |
//! | Comet `allowBySig`, EIP-712 `Authorization` | owner is you; manager is a Bulker; expiry ≤ 1 day |
//! | Bulker `invoke(actions, data)`: `ACTION_SUPPLY_ASSET`, `ACTION_SUPPLY_NATIVE_TOKEN`, `ACTION_WITHDRAW_ASSET`, `ACTION_WITHDRAW_NATIVE_TOKEN`, `ACTION_CLAIM_REWARD`, mainnet `ACTION_SUPPLY_STETH` / `ACTION_WITHDRAW_STETH` | every action decoded; every Comet listed; every `to` / `src` is you; ETH capped by `value`; `ACTION_TRANSFER_ASSET` refused |
//! | CometRewards `claim`, `claimTo` | a listed Comet; `src` and `to` are you |
//! | ERC-20 `approve` | spender is a listed Comet or Bulker |
//! | EIP-712 `Permit` (ERC-2612) | spender is a Comet or Bulker; owner is you; deadline ≤ 1 day |
//!
//! Every transaction is simulated with the shared flow checks: Comets may gain what you supply,
//! the Bulker must end with nothing.

pub mod addresses;

use {
    crate::{
        filters::{
            self,
            tokens::{self, Wrap},
            typed_data,
        },
        policy::{AppPolicy, Inspection, Rejection, Verdict, codes},
        request::{Action, Call, Request, TypedDataRequest},
        simulate::Asset,
    },
    addresses::Deployment,
    alloy::{
        primitives::{Address, B256, U256},
        sol,
        sol_types::{SolCall, SolValue},
    },
    std::{collections::BTreeSet, sync::Arc},
};

sol! {
    /// Comet (https://github.com/compound-finance/comet/blob/main/contracts/CometMainInterface.sol
    /// and CometExtInterface.sol).
    interface IComet {
        function supply(address asset, uint256 amount) external;
        function supplyTo(address dst, address asset, uint256 amount) external;
        function supplyFrom(address from, address dst, address asset, uint256 amount) external;
        function withdraw(address asset, uint256 amount) external;
        function withdrawTo(address to, address asset, uint256 amount) external;
        function withdrawFrom(address src, address to, address asset, uint256 amount) external;
        function allow(address manager, bool isAllowed) external;
        function allowBySig(address owner, address manager, bool isAllowed, uint256 nonce, uint256 expiry, uint8 v, bytes32 r, bytes32 s) external;
        function approve(address spender, uint256 amount) external returns (bool);
    }

    /// `BaseBulker` / `MainnetBulker` (https://github.com/compound-finance/comet/tree/main/contracts/bulkers).
    interface IBulker {
        function invoke(bytes32[] actions, bytes[] data) external payable;
    }

    /// `CometRewards` (https://github.com/compound-finance/comet/blob/main/contracts/CometRewards.sol).
    interface ICometRewards {
        function claim(address comet, address src, bool shouldAccrue) external;
        function claimTo(address comet, address src, address to, bool shouldAccrue) external;
    }
}

/// Longest an `Authorization` or permit signature may stay valid.
pub const MAX_SIGNATURE_EXPIRY: u64 = 24 * 3600;

/// Bulker action names (`bytes32` string literals in `BaseBulker` / `MainnetBulker`).
fn action(name: &str) -> B256 {
    let mut b = [0u8; 32];
    b[..name.len()].copy_from_slice(name.as_bytes());
    B256::from(b)
}

pub struct Compound;

pub fn policy() -> anyhow::Result<Arc<dyn AppPolicy>> {
    Ok(Arc::new(Compound))
}

fn reject(code: &'static str, msg: impl Into<String>) -> Rejection {
    Rejection::new(code, msg)
}

fn bad(e: alloy::sol_types::Error) -> Rejection {
    reject(codes::MALFORMED, e.to_string())
}

struct Plan<'a> {
    d: &'a Deployment,
    account: Address,
    insp: Inspection,
}

impl Plan<'_> {
    fn me(&self, who: Address, what: &str) -> Verdict {
        filters::recipient(self.account, who, &[], what)
    }

    fn comet(&mut self, c: Address) -> Verdict {
        if !self.d.is_comet(c) {
            return Err(reject(codes::CONTRACT, format!("{c} isn't a Compound III market on this chain")));
        }
        self.insp.expect.counterparties.insert(c);
        Ok(())
    }

    fn spend(&mut self, asset: Asset, cap: U256) {
        self.insp.expect.allow_outflow(asset, cap);
    }

    /// Supplying `asset` to `comet`: you pay at most `amount` (`type(uint256).max` repays the
    /// whole base borrow).
    fn supply(&mut self, comet: Address, asset: Address, amount: U256) {
        self.spend(Asset::Erc20 { token: asset }, amount);
        self.insp.note(format!("supply {amount} of {asset} to {comet}"));
    }

    /// Withdrawing from `comet`: base withdrawals burn your Comet balance (any amount, as
    /// `type(uint256).max` means "all"); collateral is internal accounting.
    fn withdraw(&mut self, comet: Address, asset: Address, amount: U256) {
        self.spend(Asset::Erc20 { token: comet }, amount);
        self.insp.note(format!("withdraw {amount} of {asset} from {comet}"));
    }

    /// Allowing a manager on a Comet: only the Bulker.
    fn manager(&mut self, comet: Address, manager: Address, allowed: bool) -> Verdict {
        if allowed && !self.d.is_bulker(manager) {
            return Err(reject(codes::APPROVAL, format!("allowing {manager} to manage your {comet} position")));
        }
        self.insp.note(format!("allow {manager} on {comet}: {allowed}"));
        Ok(())
    }
}

impl Compound {
    fn inspect_call(&self, plan: &mut Plan<'_>, call: &Call) -> Verdict {
        let d = plan.d;
        if d.is_comet(call.to) {
            return inspect_comet(plan, call);
        }
        if d.is_bulker(call.to) {
            return inspect_bulker(plan, call);
        }
        if call.to == d.rewards {
            filters::no_value(call)?;
            let sel = call.selector().unwrap_or_default();
            let (comet, src, to) = if sel == ICometRewards::claimCall::SELECTOR {
                let c = ICometRewards::claimCall::abi_decode(&call.data).map_err(bad)?;
                (c.comet, c.src, c.src)
            } else if sel == ICometRewards::claimToCall::SELECTOR {
                let c = ICometRewards::claimToCall::abi_decode(&call.data).map_err(bad)?;
                (c.comet, c.src, c.to)
            } else {
                return filters::selector(call, &[]);
            };
            plan.comet(comet)?;
            plan.me(src, "rewards account")?;
            plan.me(to, "rewards recipient")?;
            plan.insp.note("claim COMP rewards");
            return Ok(());
        }
        if let Some(w) = tokens::decode_wrap(call, d.wrapped_native) {
            match w {
                Wrap::Deposit(v) => plan.spend(Asset::Native, v),
                Wrap::Withdraw(v) => plan.spend(Asset::Erc20 { token: d.wrapped_native }, v),
            }
            plan.insp.expect.counterparties.insert(d.wrapped_native);
            return Ok(());
        }
        match tokens::check_approval(call, &spenders(d))? {
            Some(a) => {
                plan.insp.note(format!("approve {} on {}", a.spender(), call.to));
                Ok(())
            }
            None => Err(reject(codes::CONTRACT, format!("{} isn't a Compound contract, and the call isn't an approval", call.to))),
        }
    }
}

fn spenders(d: &Deployment) -> BTreeSet<Address> {
    d.comets.iter().map(|(c, _)| *c).chain(d.bulkers.iter().copied()).collect()
}

fn inspect_comet(plan: &mut Plan<'_>, call: &Call) -> Verdict {
    filters::no_value(call)?;
    let comet = call.to;
    plan.comet(comet)?;
    let data = &call.data;
    match call.selector().unwrap_or_default() {
        s if s == IComet::supplyCall::SELECTOR => {
            let c = IComet::supplyCall::abi_decode(data).map_err(bad)?;
            plan.supply(comet, c.asset, c.amount);
        }
        s if s == IComet::supplyToCall::SELECTOR => {
            let c = IComet::supplyToCall::abi_decode(data).map_err(bad)?;
            plan.me(c.dst, "supply destination")?;
            plan.supply(comet, c.asset, c.amount);
        }
        s if s == IComet::supplyFromCall::SELECTOR => {
            let c = IComet::supplyFromCall::abi_decode(data).map_err(bad)?;
            plan.me(c.from, "supply source")?;
            plan.me(c.dst, "supply destination")?;
            plan.supply(comet, c.asset, c.amount);
        }
        s if s == IComet::withdrawCall::SELECTOR => {
            let c = IComet::withdrawCall::abi_decode(data).map_err(bad)?;
            plan.withdraw(comet, c.asset, c.amount);
        }
        s if s == IComet::withdrawToCall::SELECTOR => {
            let c = IComet::withdrawToCall::abi_decode(data).map_err(bad)?;
            plan.me(c.to, "withdraw recipient")?;
            plan.withdraw(comet, c.asset, c.amount);
        }
        s if s == IComet::withdrawFromCall::SELECTOR => {
            let c = IComet::withdrawFromCall::abi_decode(data).map_err(bad)?;
            plan.me(c.src, "withdraw source")?;
            plan.me(c.to, "withdraw recipient")?;
            plan.withdraw(comet, c.asset, c.amount);
        }
        s if s == IComet::allowCall::SELECTOR => {
            let c = IComet::allowCall::abi_decode(data).map_err(bad)?;
            plan.manager(comet, c.manager, c.isAllowed)?;
        }
        s if s == IComet::allowBySigCall::SELECTOR => {
            let c = IComet::allowBySigCall::abi_decode(data).map_err(bad)?;
            plan.me(c.owner, "authorization owner")?;
            plan.manager(comet, c.manager, c.isAllowed)?;
        }
        s if s == IComet::approveCall::SELECTOR => {
            // Comet's ERC-20 `approve` allows (max) or disallows (0) a manager.
            let c = IComet::approveCall::abi_decode(data).map_err(bad)?;
            plan.manager(comet, c.spender, !c.amount.is_zero())?;
        }
        _ => return filters::selector(call, &[]),
    }
    Ok(())
}

fn inspect_bulker(plan: &mut Plan<'_>, call: &Call) -> Verdict {
    let d = plan.d;
    plan.insp.expect.transit.insert(call.to);
    filters::selector(call, &[IBulker::invokeCall::SELECTOR])?;
    let c = IBulker::invokeCall::abi_decode(&call.data).map_err(bad)?;
    if c.actions.len() != c.data.len() {
        return Err(reject(codes::MALFORMED, "Bulker actions and data differ in length"));
    }
    let mut native = U256::ZERO;
    for (a, data) in c.actions.iter().zip(&c.data) {
        let a = *a;
        if a == action("ACTION_SUPPLY_ASSET") {
            let (comet, to, asset, amount) = <(Address, Address, Address, U256)>::abi_decode_params(data).map_err(bad)?;
            plan.comet(comet)?;
            plan.me(to, "supply destination")?;
            plan.supply(comet, asset, amount);
        } else if a == action("ACTION_SUPPLY_NATIVE_TOKEN") {
            let (comet, to, amount) = <(Address, Address, U256)>::abi_decode_params(data).map_err(bad)?;
            plan.comet(comet)?;
            plan.me(to, "supply destination")?;
            native = native.saturating_add(amount);
            plan.insp.expect.counterparties.insert(d.wrapped_native);
            plan.insp.note(format!("supply {amount} wei of ETH to {comet}"));
        } else if a == action("ACTION_WITHDRAW_ASSET") {
            let (comet, to, asset, amount) = <(Address, Address, Address, U256)>::abi_decode_params(data).map_err(bad)?;
            plan.comet(comet)?;
            plan.me(to, "withdraw recipient")?;
            plan.withdraw(comet, asset, amount);
        } else if a == action("ACTION_WITHDRAW_NATIVE_TOKEN") {
            let (comet, to, amount) = <(Address, Address, U256)>::abi_decode_params(data).map_err(bad)?;
            plan.comet(comet)?;
            plan.me(to, "withdraw recipient")?;
            plan.withdraw(comet, d.wrapped_native, amount);
            plan.insp.expect.counterparties.insert(d.wrapped_native);
        } else if a == action("ACTION_CLAIM_REWARD") {
            let (comet, rewards, src, _) = <(Address, Address, Address, bool)>::abi_decode_params(data).map_err(bad)?;
            plan.comet(comet)?;
            filters::contract(rewards, &[d.rewards])?;
            plan.me(src, "rewards account")?;
            plan.insp.note("claim COMP rewards");
        } else if let Some((steth, wsteth)) = d.steth.filter(|_| a == action("ACTION_SUPPLY_STETH") || a == action("ACTION_WITHDRAW_STETH")) {
            let (comet, to, amount) = <(Address, Address, U256)>::abi_decode_params(data).map_err(bad)?;
            plan.comet(comet)?;
            plan.insp.expect.counterparties.insert(wsteth);
            if a == action("ACTION_SUPPLY_STETH") {
                plan.me(to, "supply destination")?;
                plan.spend(Asset::Erc20 { token: steth }, amount);
                plan.insp.note(format!("supply {amount} stETH as wstETH to {comet}"));
            } else {
                plan.me(to, "withdraw recipient")?;
                plan.withdraw(comet, wsteth, amount);
            }
        } else {
            // ACTION_TRANSFER_ASSET moves your Comet balance to someone else.
            let name = String::from_utf8_lossy(a.as_slice()).trim_end_matches('\0').to_string();
            return Err(reject(codes::UNSUPPORTED, format!("Bulker action {name}")));
        }
    }
    if call.value != native {
        return Err(reject(codes::VALUE, format!("the call sends {} wei, the actions supply {native}", call.value)));
    }
    plan.spend(Asset::Native, native);
    Ok(())
}

impl AppPolicy for Compound {
    fn id(&self) -> &'static str {
        "compound"
    }

    fn chains(&self) -> Vec<u64> {
        addresses::CHAINS.to_vec()
    }

    fn inspect(&self, req: &Request) -> Result<Inspection, Rejection> {
        let d = addresses::deployment(req.chain_id).ok_or_else(|| reject(codes::CHAIN, "no Compound III deployment"))?;
        match &req.action {
            Action::Transactions { calls } => {
                let mut plan = Plan { d: &d, account: req.account, insp: Inspection { simulate: true, ..Default::default() } };
                plan.insp.expect.spenders.extend(spenders(&d));
                for call in calls {
                    self.inspect_call(&mut plan, call)?;
                }
                Ok(plan.insp)
            }
            Action::TypedData(td) => inspect_typed_data(&d, req, td),
            _ => Err(reject(codes::UNSUPPORTED, "not a transaction or typed data")),
        }
    }
}

fn inspect_typed_data(d: &Deployment, req: &Request, td: &TypedDataRequest) -> Result<Inspection, Rejection> {
    let mut insp = Inspection::default();
    if td.primary_type() == "Authorization" {
        let comets: Vec<Address> = d.comets.iter().map(|(c, _)| *c).collect();
        typed_data::check_domain(td, req.chain_id, &comets)?;
        let m = td.message();
        filters::recipient(req.account, typed_data::field_address(m, "owner")?, &[], "authorization owner")?;
        let manager = typed_data::field_address(m, "manager")?;
        let allowed = m.get("isAllowed").and_then(|v| v.as_bool()).ok_or_else(|| reject(codes::TYPED_DATA, "Authorization without isAllowed"))?;
        if allowed && !d.is_bulker(manager) {
            return Err(reject(codes::APPROVAL, format!("authorizing {manager} to manage your position")));
        }
        filters::deadline(req.now, typed_data::field_u256(m, "expiry")?, MAX_SIGNATURE_EXPIRY, "authorization expiry")?;
        insp.note(format!("authorize {manager}: {allowed}"));
        return Ok(insp);
    }
    if let Some(p) = typed_data::erc20_permit(td)? {
        typed_data::check_domain(td, req.chain_id, &[p.token])?;
        let sp: Vec<Address> = spenders(d).into_iter().collect();
        typed_data::check_erc20_permit(&p, req.account, req.now, &sp, MAX_SIGNATURE_EXPIRY)?;
        insp.note(format!("permit {} of {} to {}", p.value, p.token, p.spender));
        return Ok(insp);
    }
    Err(reject(codes::TYPED_DATA, format!("Compound never asks to sign {}", td.primary_type())))
}

#[cfg(test)]
mod tests;
