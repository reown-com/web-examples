//! Router NG `exchange(_route, _swap_params, _amount, _expected[, _pools[, _receiver]])`.
//!
//! The route is `[token, pool, token, pool, …]`, up to 5 hops, zero-padded; `_swap_params[k]` is
//! `[i, j, swap_type, pool_type, n_coins]` for hop `k`
//! (https://docs.curve.finance/developer/amm/router/curve-router-ng). Every hop is decoded:
//! - `swap_type` 1, 2 (`exchange`, `exchange_underlying`): a pool from Curve's API, or a LLAMMA
//!   of a known market; the hop's tokens are the pool's `coins[i]` / `coins[j]` (underlying for
//!   2), with ETH and WETH as one;
//! - 3 (through a zap): the zap is a pool's zap from the API or the chain's meta zap, and
//!   `_pools[k]` a pool from the API;
//! - 4–7 (add / remove liquidity as a swap): a pool from the API;
//! - 8 (wrap, stake): the token contract itself, one of the router's own constants;
//! - 9 (Synthetix) and anything else: refused.

#![allow(missing_docs)]

use {
    super::{Plan, addresses::NATIVE, reject},
    crate::{
        filters,
        policy::{Verdict, codes},
        request::Call,
    },
    alloy::{
        primitives::{Address, U256},
        sol,
        sol_types::SolCall,
    },
};

sol! {
    interface IRouterNG {
        function exchange(address[11] _route, uint256[5][5] _swap_params, uint256 _amount, uint256 _expected) external payable returns (uint256);
        function exchange(address[11] _route, uint256[5][5] _swap_params, uint256 _amount, uint256 _expected, address[5] _pools) external payable returns (uint256);
        function exchange(address[11] _route, uint256[5][5] _swap_params, uint256 _amount, uint256 _expected, address[5] _pools, address _receiver) external payable returns (uint256);
    }
}

pub struct Exchange {
    pub route: [Address; 11],
    pub params: [[U256; 5]; 5],
    pub amount: U256,
    pub expected: U256,
    pub pools: [Address; 5],
    pub receiver: Option<Address>,
}

pub fn decode(call: &Call) -> Option<Exchange> {
    use IRouterNG::*;
    let sel = call.selector()?;
    if sel == exchange_0Call::SELECTOR {
        let c = exchange_0Call::abi_decode_validate(&call.data).ok()?;
        return Some(Exchange {
            route: c._route,
            params: c._swap_params,
            amount: c._amount,
            expected: c._expected,
            pools: [Address::ZERO; 5],
            receiver: None,
        });
    }
    if sel == exchange_1Call::SELECTOR {
        let c = exchange_1Call::abi_decode_validate(&call.data).ok()?;
        return Some(Exchange {
            route: c._route,
            params: c._swap_params,
            amount: c._amount,
            expected: c._expected,
            pools: c._pools,
            receiver: None,
        });
    }
    if sel == exchange_2Call::SELECTOR {
        let c = exchange_2Call::abi_decode_validate(&call.data).ok()?;
        return Some(Exchange {
            route: c._route,
            params: c._swap_params,
            amount: c._amount,
            expected: c._expected,
            pools: c._pools,
            receiver: Some(c._receiver),
        });
    }
    None
}

fn small(v: U256, what: &str) -> Result<usize, crate::policy::Rejection> {
    usize::try_from(v)
        .ok()
        .filter(|v| *v < 16)
        .ok_or_else(|| reject(codes::MALFORMED, format!("{what} {v} is out of range")))
}

pub fn inspect(plan: &mut Plan<'_>, call: &Call) -> Verdict {
    let x = decode(call).ok_or_else(|| {
        reject(
            codes::SELECTOR,
            "Router NG call other than a well-formed exchange",
        )
    })?;
    // The router pays `_receiver`, which defaults to the sender.
    plan.recipient(x.receiver.unwrap_or(plan.account), "swap receiver")?;
    let input = x.route[0];
    if input.is_zero() {
        return Err(reject(codes::MALFORMED, "a route without an input token"));
    }
    let mut token = input;
    let mut hops = 0;
    for k in 0..5 {
        let pool = x.route[2 * k + 1];
        if pool.is_zero() {
            // The rest of the route, parameters and zap pools must be empty.
            if x.route[2 * k + 1..].iter().any(|a| !a.is_zero())
                || x.params[k..].iter().flatten().any(|v| !v.is_zero())
                || x.pools[k..].iter().any(|a| !a.is_zero())
            {
                return Err(reject(codes::MALFORMED, "route data after its last hop"));
            }
            break;
        }
        let out = x.route[2 * k + 2];
        if out.is_zero() {
            return Err(reject(codes::MALFORMED, "a hop without an output token"));
        }
        hop(plan, pool, token, out, &x.params[k], x.pools[k])?;
        token = out;
        hops += 1;
    }
    if hops == 0 {
        return Err(reject(codes::MALFORMED, "a route without a hop"));
    }
    if input == NATIVE {
        // The router asserts `msg.value == _amount` for ETH.
        if call.value != x.amount {
            return Err(reject(
                codes::VALUE,
                "an ETH swap whose value isn't its amount",
            ));
        }
        plan.spend(NATIVE, x.amount);
    } else {
        filters::no_value(call)?;
        plan.spend(input, x.amount);
    }
    plan.min_gain(token, x.expected, "swap output");
    plan.transit(call.to);
    plan.note(format!(
        "Router NG swap of {} {input} for at least {} {token} in {hops} hops",
        x.amount, x.expected
    ));
    Ok(())
}

fn same_coin(plan: &Plan<'_>, a: Address, b: Address) -> bool {
    a == b || (plan.is_eth(a) && plan.is_eth(b))
}

fn hop(
    plan: &mut Plan<'_>,
    pool: Address,
    token_in: Address,
    token_out: Address,
    p: &[U256; 5],
    zap_pool: Address,
) -> Verdict {
    let (i, j) = (small(p[0], "coin index")?, small(p[1], "coin index")?);
    let swap_type = small(p[2], "swap_type")?;
    let known = plan.reg.pools.get(&pool).cloned();
    match swap_type {
        1 | 2 => {
            if let Some(info) = &known {
                let coins = if swap_type == 2 && !info.underlying.is_empty() {
                    &info.underlying
                } else {
                    &info.coins
                };
                let (Some(ci), Some(cj)) = (coins.get(i), coins.get(j)) else {
                    return Err(reject(
                        codes::MALFORMED,
                        format!("coin index out of range for pool {pool}"),
                    ));
                };
                if !same_coin(plan, *ci, token_in) || !same_coin(plan, *cj, token_out) {
                    return Err(reject(
                        codes::MALFORMED,
                        format!("the route's tokens aren't pool {pool}'s coins {i} and {j}"),
                    ));
                }
                if let Some(b) = info.base_pool {
                    plan.counterparty(b);
                }
            } else if !plan.is_llamma(pool) {
                return Err(unknown(pool));
            }
        }
        3 => {
            let zap_ok = pool == plan.core.meta_zap
                || plan.reg.pools.values().any(|p| p.zap == Some(pool));
            let Some(info) = plan.reg.pools.get(&zap_pool).cloned() else {
                return Err(unknown(zap_pool));
            };
            if !zap_ok {
                return Err(reject(
                    codes::CONTRACT,
                    format!("{pool} isn't a Curve zap"),
                ));
            }
            plan.counterparty(zap_pool);
            if let Some(b) = info.base_pool {
                plan.counterparty(b);
            }
            plan.transit(pool);
        }
        4..=7 => {
            let Some(info) = known else {
                return Err(unknown(pool));
            };
            if let Some(b) = info.base_pool {
                plan.counterparty(b);
            }
        }
        8 => {
            if !plan.core.router_wrappers.contains(&pool) {
                return Err(reject(
                    codes::CONTRACT,
                    format!("{pool} isn't a token Router NG wraps or stakes into"),
                ));
            }
        }
        9 => {
            return Err(reject(
                "curve_synthetix_swap",
                "Synthetix cross-asset swaps aren't signed",
            ));
        }
        t => {
            return Err(reject(
                codes::MALFORMED,
                format!("unknown swap_type {t}"),
            ));
        }
    }
    // `_pools[k]` is read for zaps; the frontend also fills it with the hop's pool.
    if !zap_pool.is_zero() && zap_pool != pool && !plan.reg.pools.contains_key(&zap_pool) {
        return Err(unknown(zap_pool));
    }
    plan.counterparty(pool);
    plan.counterparty(zap_pool);
    Ok(())
}

fn unknown(pool: Address) -> crate::policy::Rejection {
    reject(
        "curve_unknown_pool",
        format!("{pool} isn't a pool Curve's API lists on this chain"),
    )
}
