//! Direct pool calls and `DepositAndStakeZap.deposit_and_stake`.
//!
//! Curve has shipped many pool generations (classic stableswap, lending, metapools, crypto v2,
//! twocrypto-ng, tricrypto-ng, stableswap-ng), each with its own overloads: `int128` or `uint256`
//! coin indexes, fixed `uint256[N]` or dynamic `uint256[]` amounts, optional `use_eth` /
//! `use_underlying` / `claim_admin_fees` flags and an optional `receiver`. The decoder lists every
//! overload of the user-facing functions and reads arguments by role:
//! - every `address` argument is a receiver and must be you;
//! - `bool` flags choose between a coin and its underlying or ETH form, so both are allowed,
//!   each within the same cap.
//!
//! The pool's coins come from Curve's API, so each amount caps the coin it is for. Anything else
//! a pool exposes (`exchange_received`, admin functions, legacy deposit zaps) is refused.

#![allow(missing_docs)]

use {
    super::{MinGain, Plan, addresses::NATIVE, asset, registry::Pool, reject},
    crate::{
        filters,
        policy::{Rejection, Verdict, codes},
        request::Call,
    },
    alloy::{
        dyn_abi::{DynSolValue, JsonAbiExt},
        json_abi::Function,
        primitives::{Address, U256},
        sol,
        sol_types::SolCall,
    },
    std::sync::LazyLock,
};

sol! {
    interface IDepositAndStakeZap {
        function deposit_and_stake(address deposit, address lp_token, address gauge, uint256 n_coins, address[] coins, uint256[] amounts, uint256 min_mint_amount, bool use_underlying, bool use_dynarray, address pool) external payable;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Exchange { underlying: bool },
    AddLiquidity,
    RemoveLiquidity,
    RemoveOneCoin,
    RemoveImbalance,
}

pub struct Sig {
    pub f: Function,
    pub kind: Kind,
}

/// Every overload of the pool functions curve.finance calls, across pool generations.
pub static SIGS: LazyLock<Vec<Sig>> = LazyLock::new(|| {
    let mut out = Vec::new();
    let mut add = |sig: String, kind: Kind| {
        let f = Function::parse(&sig).expect("valid signature");
        if !out.iter().any(|s: &Sig| s.f.selector() == f.selector()) {
            out.push(Sig { f, kind });
        }
    };
    let arrays: Vec<String> = (2..=8)
        .map(|n| format!("uint256[{n}]"))
        .chain(["uint256[]".to_owned()])
        .collect();
    for idx in ["int128", "uint256"] {
        for (name, underlying) in [("exchange", false), ("exchange_underlying", true)] {
            for tail in ["", ",address", ",bool", ",bool,address"] {
                add(
                    format!("{name}({idx},{idx},uint256,uint256{tail})"),
                    Kind::Exchange { underlying },
                );
            }
        }
        for tail in ["", ",address", ",bool", ",bool,address"] {
            add(
                format!("remove_liquidity_one_coin(uint256,{idx},uint256{tail})"),
                Kind::RemoveOneCoin,
            );
        }
    }
    for arr in &arrays {
        for tail in ["", ",address", ",bool", ",bool,address"] {
            add(
                format!("add_liquidity({arr},uint256{tail})"),
                Kind::AddLiquidity,
            );
        }
        for tail in [
            "",
            ",address",
            ",bool",
            ",bool,address",
            ",address,bool",
            ",bool,address,bool",
        ] {
            add(
                format!("remove_liquidity(uint256,{arr}{tail})"),
                Kind::RemoveLiquidity,
            );
        }
        for tail in ["", ",address", ",bool"] {
            add(
                format!("remove_liquidity_imbalance({arr},uint256{tail})"),
                Kind::RemoveImbalance,
            );
        }
    }
    out
});

/// Decodes `call` against [`SIGS`]. The encoding must be canonical (re-encoding the decoded
/// values gives the same bytes), so nothing hides in padding or trailing data.
pub fn decode(call: &Call) -> Option<(Kind, Vec<DynSolValue>)> {
    let sel = call.selector()?;
    let sig = SIGS.iter().find(|s| s.f.selector().0 == sel)?;
    let vals = sig.f.abi_decode_input(&call.data[4..]).ok()?;
    let again = sig.f.abi_encode_input(&vals).ok()?;
    (again == call.data.as_ref()).then_some((sig.kind, vals))
}

fn malformed(msg: impl Into<String>) -> Rejection {
    reject(codes::MALFORMED, msg)
}

fn uint(v: &DynSolValue) -> Result<U256, Rejection> {
    match v {
        DynSolValue::Uint(u, _) => Ok(*u),
        DynSolValue::Int(i, _) if !i.is_negative() => Ok(i.into_raw()),
        _ => Err(malformed("expected a non-negative number")),
    }
}

fn index(v: &DynSolValue) -> Result<usize, Rejection> {
    usize::try_from(uint(v)?)
        .ok()
        .filter(|i| *i < 8)
        .ok_or_else(|| malformed("coin index out of range"))
}

fn amounts(v: &DynSolValue) -> Result<Vec<U256>, Rejection> {
    match v {
        DynSolValue::FixedArray(a) | DynSolValue::Array(a) => a.iter().map(uint).collect(),
        _ => Err(malformed("expected amounts")),
    }
}

/// The coin at `i`: `coins[i]`, and `underlying[i]` when the call may use underlying coins.
fn coins_at(pool: &Pool, i: usize, underlying: bool) -> Vec<Address> {
    let mut out: Vec<Address> = Vec::new();
    if underlying {
        out.extend(pool.underlying.get(i));
        if pool.underlying.is_empty() {
            out.extend(pool.coins.get(i));
        }
    } else {
        out.extend(pool.coins.get(i));
        // A `use_underlying` / `use_eth` flag may pick the underlying coin instead.
        out.extend(pool.underlying.get(i).filter(|_| pool.base_pool.is_none()));
    }
    out.dedup();
    out
}

/// `coins` (each capped at `amount`), with the ETH they may take from `value`.
fn pay(plan: &mut Plan<'_>, coins: &[Address], amount: U256) -> U256 {
    let mut eth = U256::ZERO;
    for c in coins {
        if plan.is_eth(*c) {
            eth = amount;
        }
        if *c != NATIVE {
            plan.spend(*c, amount);
        }
    }
    eth
}

fn gain_any(plan: &mut Plan<'_>, coins: &[Address], amount: U256, what: &str) {
    if amount.is_zero() || coins.is_empty() {
        return;
    }
    let mut assets: Vec<_> = coins.iter().map(|c| asset(*c)).collect();
    if coins.iter().any(|c| plan.is_eth(*c)) {
        assets.extend([super::Asset::Native, asset(plan.core.wrapped_native)]);
    }
    assets.sort();
    assets.dedup();
    plan.data.min_gains.push(MinGain {
        assets,
        amount,
        what: what.into(),
    });
}

pub fn inspect(plan: &mut Plan<'_>, call: &Call) -> Verdict {
    let pool = plan.reg.pools[&call.to].clone();
    let (kind, vals) = decode(call).ok_or_else(|| {
        reject(
            codes::SELECTOR,
            format!(
                "call to pool {} that isn't a swap or a liquidity change curve.finance makes",
                call.to
            ),
        )
    })?;
    for v in &vals {
        if let DynSolValue::Address(a) = v {
            plan.recipient(*a, "pool receiver")?;
        }
    }
    plan.counterparty(pool.address);
    if let Some(b) = pool.base_pool {
        plan.counterparty(b);
    }
    match kind {
        Kind::Exchange { underlying } => {
            let (i, j) = (index(&vals[0])?, index(&vals[1])?);
            let (dx, min_dy) = (uint(&vals[2])?, uint(&vals[3])?);
            let (cin, cout) = (
                coins_at(&pool, i, underlying),
                coins_at(&pool, j, underlying),
            );
            if cin.is_empty() || cout.is_empty() || i == j {
                return Err(malformed(format!("no coins {i} → {j} in pool {}", pool.address)));
            }
            let eth = pay(plan, &cin, dx);
            plan.native(call, eth)?;
            gain_any(plan, &cout, min_dy, "swap output");
            plan.note(format!("swap {dx} of coin {i} for coin {j} in {}", pool.address));
        }
        Kind::AddLiquidity => {
            let amts = amounts(&vals[0])?;
            let min_mint = uint(&vals[1])?;
            let mut eth = U256::ZERO;
            for (k, a) in amts.iter().enumerate().filter(|(_, a)| !a.is_zero()) {
                let cs = coins_at(&pool, k, false);
                if cs.is_empty() {
                    return Err(malformed(format!(
                        "an amount for coin {k}, which pool {} doesn't have",
                        pool.address
                    )));
                }
                eth = eth.saturating_add(pay(plan, &cs, *a));
            }
            plan.native(call, eth)?;
            plan.min_gain(pool.lp_token, min_mint, "LP tokens");
            plan.note(format!("add liquidity to {}", pool.address));
        }
        Kind::RemoveLiquidity | Kind::RemoveOneCoin | Kind::RemoveImbalance => {
            filters::no_value(call)?;
            let burn = match kind {
                Kind::RemoveImbalance => uint(&vals[1])?,
                _ => uint(&vals[0])?,
            };
            plan.spend(pool.lp_token, burn);
            if kind == Kind::RemoveOneCoin {
                let i = index(&vals[1])?;
                let cs = coins_at(&pool, i, false);
                if cs.is_empty() {
                    return Err(malformed(format!("no coin {i} in pool {}", pool.address)));
                }
                gain_any(plan, &cs, uint(&vals[2])?, "withdrawn coin");
            }
            plan.note(format!("remove liquidity from {}", pool.address));
        }
    }
    Ok(())
}

/// `deposit_and_stake(deposit, lp_token, gauge, n_coins, coins, amounts, min_mint_amount,
/// use_underlying, use_dynarray, pool)`: the zap adds liquidity through `deposit` (the pool, its
/// zap, or the meta zap for `pool`), then stakes the LP tokens in `gauge` for the sender.
pub fn deposit_and_stake(plan: &mut Plan<'_>, call: &Call) -> Verdict {
    let c = IDepositAndStakeZap::deposit_and_stakeCall::abi_decode_validate(&call.data)
        .map_err(|_| reject(codes::SELECTOR, "zap call other than deposit_and_stake"))?;
    let pool_addr = *plan
        .reg
        .by_lp
        .get(&c.lp_token)
        .ok_or_else(|| reject("curve_unknown_pool", format!("LP token {} isn't one Curve's API lists", c.lp_token)))?;
    let pool = plan.reg.pools[&pool_addr].clone();
    if pool.gauge != Some(c.gauge) {
        return Err(reject(
            codes::CONTRACT,
            format!("{} isn't the gauge of pool {pool_addr}", c.gauge),
        ));
    }
    let via_meta_zap = c.deposit == plan.core.meta_zap && c.pool == pool_addr;
    if !(c.deposit == pool_addr || Some(c.deposit) == pool.zap || via_meta_zap) {
        return Err(reject(
            codes::CONTRACT,
            format!("{} isn't pool {pool_addr} or its zap", c.deposit),
        ));
    }
    if !c.pool.is_zero() && c.pool != pool_addr {
        return Err(reject(codes::CONTRACT, format!("{} isn't pool {pool_addr}", c.pool)));
    }
    let n = usize::try_from(c.n_coins)
        .ok()
        .filter(|n| *n <= c.coins.len() && c.coins.len() == c.amounts.len())
        .ok_or_else(|| malformed("n_coins doesn't match the coins"))?;
    let expected = if c.use_underlying && !pool.underlying.is_empty() {
        &pool.underlying
    } else {
        &pool.coins
    };
    let mut eth = U256::ZERO;
    for k in 0..c.coins.len() {
        let (coin, amount) = (c.coins[k], c.amounts[k]);
        if k >= n {
            if !coin.is_zero() || !amount.is_zero() {
                return Err(malformed("coins after n_coins"));
            }
            continue;
        }
        if expected.get(k) != Some(&coin) {
            return Err(malformed(format!(
                "coin {k} is {coin}, not pool {pool_addr}'s"
            )));
        }
        if amount.is_zero() {
            continue;
        }
        eth = eth.saturating_add(pay(plan, &[coin], amount));
    }
    plan.native(call, eth)?;
    plan.transit(call.to);
    if c.deposit != pool_addr {
        plan.transit(c.deposit);
    }
    plan.counterparty(pool_addr);
    plan.counterparty(c.gauge);
    if let Some(b) = pool.base_pool {
        plan.counterparty(b);
    }
    // `min_mint_amount` is enforced by the pool. Old gauges emit no `Transfer` for their
    // tokens, so the staked amount isn't checked again here.
    plan.note(format!("deposit into {pool_addr} and stake in {}", c.gauge));
    Ok(())
}
