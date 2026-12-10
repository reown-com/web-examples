//! Uniswap v4 action plans: `abi.encode(bytes actions, bytes[] params)`, one byte per action
//! (https://github.com/Uniswap/v4-periphery/blob/main/src/libraries/Actions.sol). The same
//! encoding drives the Universal Router's `V4_SWAP` (V4Router actions) and the PositionManager's
//! `modifyLiquidities` (position actions).
//!
//! Recipient sentinels (`ActionConstants`): `address(1)` is the caller (the user), `address(2)`
//! is the contract itself (router or position manager).

#![allow(missing_docs)]

use {
    super::{Plan, pools::is_contract_balance},
    crate::{
        policy::{Rejection, Verdict, codes},
        simulate::Asset,
    },
    alloy::{
        primitives::{Address, Bytes, U256},
        sol,
        sol_types::{SolType, SolValue},
    },
    std::collections::{BTreeMap, BTreeSet},
};

sol! {
    struct PoolKey {
        address currency0;
        address currency1;
        uint24 fee;
        int24 tickSpacing;
        address hooks;
    }

    struct PathKey {
        address intermediateCurrency;
        uint24 fee;
        int24 tickSpacing;
        address hooks;
        bytes hookData;
    }

    // v4-periphery as deployed with Universal Router v2.0.
    struct ExactInputSingleParamsV0 { PoolKey poolKey; bool zeroForOne; uint128 amountIn; uint128 amountOutMinimum; bytes hookData; }
    struct ExactInputParamsV0 { address currencyIn; PathKey[] path; uint128 amountIn; uint128 amountOutMinimum; }
    struct ExactOutputSingleParamsV0 { PoolKey poolKey; bool zeroForOne; uint128 amountOut; uint128 amountInMaximum; bytes hookData; }
    struct ExactOutputParamsV0 { address currencyOut; PathKey[] path; uint128 amountOut; uint128 amountInMaximum; }

    // v4-periphery with per-hop price limits (Universal Router v2.1.x).
    struct ExactInputSingleParamsV1 { PoolKey poolKey; bool zeroForOne; uint128 amountIn; uint128 amountOutMinimum; uint256 minHopPriceX36; bytes hookData; }
    struct ExactInputParamsV1 { address currencyIn; PathKey[] path; uint256[] minHopPriceX36; uint128 amountIn; uint128 amountOutMinimum; }
    struct ExactOutputSingleParamsV1 { PoolKey poolKey; bool zeroForOne; uint128 amountOut; uint128 amountInMaximum; uint256 minHopPriceX36; bytes hookData; }
    struct ExactOutputParamsV1 { address currencyOut; PathKey[] path; uint256[] minHopPriceX36; uint128 amountOut; uint128 amountInMaximum; }

    struct MintParams { PoolKey poolKey; int24 tickLower; int24 tickUpper; uint256 liquidity; uint128 amount0Max; uint128 amount1Max; address owner; bytes hookData; }
    struct MintFromDeltasParams { PoolKey poolKey; int24 tickLower; int24 tickUpper; uint128 amount0Max; uint128 amount1Max; address owner; bytes hookData; }
    struct IncreaseParams { uint256 tokenId; uint256 liquidity; uint128 amount0Max; uint128 amount1Max; bytes hookData; }
    struct IncreaseFromDeltasParams { uint256 tokenId; uint128 amount0Max; uint128 amount1Max; bytes hookData; }
    struct DecreaseParams { uint256 tokenId; uint256 liquidity; uint128 amount0Min; uint128 amount1Min; bytes hookData; }
    struct BurnParams { uint256 tokenId; uint128 amount0Min; uint128 amount1Min; bytes hookData; }
}

pub const INCREASE_LIQUIDITY: u8 = 0x00;
pub const DECREASE_LIQUIDITY: u8 = 0x01;
pub const MINT_POSITION: u8 = 0x02;
pub const BURN_POSITION: u8 = 0x03;
pub const INCREASE_LIQUIDITY_FROM_DELTAS: u8 = 0x04;
pub const MINT_POSITION_FROM_DELTAS: u8 = 0x05;
pub const SWAP_EXACT_IN_SINGLE: u8 = 0x06;
pub const SWAP_EXACT_IN: u8 = 0x07;
pub const SWAP_EXACT_OUT_SINGLE: u8 = 0x08;
pub const SWAP_EXACT_OUT: u8 = 0x09;
pub const SETTLE: u8 = 0x0b;
pub const SETTLE_ALL: u8 = 0x0c;
pub const SETTLE_PAIR: u8 = 0x0d;
pub const TAKE: u8 = 0x0e;
pub const TAKE_ALL: u8 = 0x0f;
pub const TAKE_PORTION: u8 = 0x10;
pub const TAKE_PAIR: u8 = 0x11;
pub const CLOSE_CURRENCY: u8 = 0x12;
pub const CLEAR_OR_TAKE: u8 = 0x13;
pub const SWEEP: u8 = 0x14;
pub const WRAP: u8 = 0x15;
pub const UNWRAP: u8 = 0x16;

pub const MSG_SENDER: Address = Address::with_last_byte(1);
pub const ADDRESS_THIS: Address = Address::with_last_byte(2);

/// Where the plan runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Executor {
    /// The Universal Router (`V4_SWAP`). `per_hop` selects the v2.1 swap param layout.
    Router { address: Address, per_hop: bool },
    /// The v4 PositionManager.
    PositionManager { address: Address },
}

impl Executor {
    fn address(self) -> Address {
        match self {
            Self::Router { address, .. } | Self::PositionManager { address } => address,
        }
    }
}

fn bad(msg: impl Into<String>) -> Rejection {
    Rejection::new(codes::MALFORMED, msg)
}

fn decode<T: SolType>(data: &[u8], what: &str) -> Result<T::RustType, Rejection>
where
    for<'a> T::Token<'a>: alloy::sol_types::abi::TokenSeq<'a>,
{
    T::abi_decode_params(data).map_err(|e| bad(format!("{what}: {e}")))
}

fn decode_struct<T: SolValue + From<<<T as SolValue>::SolType as SolType>::RustType>>(data: &[u8], what: &str) -> Result<T, Rejection> {
    T::abi_decode(data).map_err(|e| bad(format!("{what}: {e}")))
}

/// Decodes and checks a v4 action plan.
pub fn inspect_plan(plan: &mut Plan<'_>, exec: Executor, unlock_data: &[u8], allowed_hooks: &BTreeSet<Address>) -> Verdict {
    let (actions, params) = <(Bytes, Vec<Bytes>)>::abi_decode_params(unlock_data).map_err(|e| bad(format!("v4 plan: {e}")))?;
    if actions.len() != params.len() {
        return Err(bad("v4 plan: actions and params differ in length"));
    }
    let me = exec.address();
    let account = plan.account;
    let map = |r: Address| match r {
        MSG_SENDER => account,
        ADDRESS_THIS => me,
        r => r,
    };
    // Input caps per currency from swaps and liquidity actions, used by settles that pay "the
    // open delta" (amount 0) rather than a fixed amount.
    let mut caps: BTreeMap<Address, U256> = BTreeMap::new();
    let mut pending_pair_caps: Vec<(U256, U256)> = Vec::new();
    let cap = |caps: &mut BTreeMap<Address, U256>, c: Address, a: U256| {
        let e = caps.entry(c).or_insert(U256::ZERO);
        *e = e.saturating_add(a);
    };
    let router = matches!(exec, Executor::Router { .. });
    let per_hop = matches!(exec, Executor::Router { per_hop: true, .. });
    let check_hooks = |plan: &mut Plan<'_>, hooks: Address| {
        if hooks != Address::ZERO {
            let allowed = if allowed_hooks.contains(&hooks) { "allowed" } else { "may not receive value" };
            plan.note(format!("v4 pool with hooks {hooks} ({allowed})"));
        }
    };
    let pool_manager = plan.d.v4_pool_manager;
    plan.expect().counterparties.insert(pool_manager);
    for (action, p) in actions.iter().zip(params.iter()) {
        let p: &[u8] = p;
        match *action {
            SWAP_EXACT_IN_SINGLE | SWAP_EXACT_IN | SWAP_EXACT_OUT_SINGLE | SWAP_EXACT_OUT if router => {
                let (key_hooks, input, amount) = decode_swap(*action, p, per_hop)?;
                for h in key_hooks {
                    check_hooks(plan, h);
                }
                cap(&mut caps, input, amount);
                plan.note(format!("v4 swap, input {input} up to {amount}"));
            }
            MINT_POSITION | MINT_POSITION_FROM_DELTAS if !router => {
                let (key, owner, a0, a1) = if *action == MINT_POSITION {
                    let m = decode_struct_params::<MintParams>(p, "MINT_POSITION")?;
                    (m.poolKey, m.owner, U256::from(m.amount0Max), U256::from(m.amount1Max))
                } else {
                    let m = decode_struct_params::<MintFromDeltasParams>(p, "MINT_POSITION_FROM_DELTAS")?;
                    (m.poolKey, m.owner, U256::from(m.amount0Max), U256::from(m.amount1Max))
                };
                if map(owner) != account {
                    return Err(Rejection::new(codes::RECIPIENT, format!("the new position's owner {owner} isn't you")));
                }
                check_hooks(plan, key.hooks);
                cap(&mut caps, key.currency0, a0);
                cap(&mut caps, key.currency1, a1);
                plan.note(format!("v4 mint position {}/{}", key.currency0, key.currency1));
            }
            INCREASE_LIQUIDITY | INCREASE_LIQUIDITY_FROM_DELTAS if !router => {
                let (id, a0, a1) = if *action == INCREASE_LIQUIDITY {
                    let m = decode_struct_params::<IncreaseParams>(p, "INCREASE_LIQUIDITY")?;
                    (m.tokenId, U256::from(m.amount0Max), U256::from(m.amount1Max))
                } else {
                    let m = decode_struct_params::<IncreaseFromDeltasParams>(p, "INCREASE_LIQUIDITY_FROM_DELTAS")?;
                    (m.tokenId, U256::from(m.amount0Max), U256::from(m.amount1Max))
                };
                // The currencies are named by the SETTLE_PAIR that pays for it.
                pending_pair_caps.push((a0, a1));
                plan.note(format!("v4 increase position {id}"));
            }
            DECREASE_LIQUIDITY if !router => {
                let m = decode_struct_params::<DecreaseParams>(p, "DECREASE_LIQUIDITY")?;
                plan.note(format!("v4 decrease position {}", m.tokenId));
            }
            BURN_POSITION if !router => {
                let m = decode_struct_params::<BurnParams>(p, "BURN_POSITION")?;
                plan.expect().allow_outflow(Asset::Erc721 { token: me, id: m.tokenId }, U256::from(1));
                plan.note(format!("v4 burn position {}", m.tokenId));
            }
            SETTLE => {
                let (currency, amount, payer_is_user) = decode::<(alloy::sol_types::sol_data::Address, alloy::sol_types::sol_data::Uint<256>, alloy::sol_types::sol_data::Bool)>(p, "SETTLE")?;
                if payer_is_user && currency != Address::ZERO {
                    if is_contract_balance(amount) {
                        return Err(bad("SETTLE of the contract balance paid by the user"));
                    }
                    let c = if amount.is_zero() { caps.get(&currency).copied().unwrap_or_default() } else { amount };
                    if c.is_zero() {
                        return Err(Rejection::new(codes::UNEXPECTED_FLOW, format!("SETTLE of {currency} with no bound on what you pay")));
                    }
                    plan.spend(currency, c);
                }
            }
            SETTLE_ALL => {
                let (currency, max) = decode::<(alloy::sol_types::sol_data::Address, alloy::sol_types::sol_data::Uint<256>)>(p, "SETTLE_ALL")?;
                plan.spend(currency, max);
            }
            SETTLE_PAIR if !router => {
                let (c0, c1) = decode::<(alloy::sol_types::sol_data::Address, alloy::sol_types::sol_data::Address)>(p, "SETTLE_PAIR")?;
                let (mut a0, mut a1) = (caps.remove(&c0).unwrap_or_default(), caps.remove(&c1).unwrap_or_default());
                for (x, y) in pending_pair_caps.drain(..) {
                    a0 = a0.saturating_add(x);
                    a1 = a1.saturating_add(y);
                }
                plan.spend(c0, a0);
                plan.spend(c1, a1);
            }
            TAKE => {
                let (currency, recipient, _amount) = decode::<(alloy::sol_types::sol_data::Address, alloy::sol_types::sol_data::Address, alloy::sol_types::sol_data::Uint<256>)>(p, "TAKE")?;
                let r = map(recipient);
                if r != account && r != me {
                    return Err(Rejection::new(codes::RECIPIENT, format!("TAKE of {currency} to {r}, not you")));
                }
            }
            TAKE_ALL | CLEAR_OR_TAKE | CLOSE_CURRENCY => {
                // Paid to the caller (the user), or settles nothing.
            }
            TAKE_PORTION if router => {
                let (_currency, recipient, bips) = decode::<(alloy::sol_types::sol_data::Address, alloy::sol_types::sol_data::Address, alloy::sol_types::sol_data::Uint<256>)>(p, "TAKE_PORTION")?;
                let r = map(recipient);
                if r != account && r != me {
                    plan.fee(r, bips)?;
                }
            }
            TAKE_PAIR if !router => {
                let (_c0, _c1, recipient) = decode::<(alloy::sol_types::sol_data::Address, alloy::sol_types::sol_data::Address, alloy::sol_types::sol_data::Address)>(p, "TAKE_PAIR")?;
                let r = map(recipient);
                if r != account && r != me {
                    return Err(Rejection::new(codes::RECIPIENT, format!("TAKE_PAIR to {r}, not you")));
                }
            }
            SWEEP if !router => {
                let (_c, to) = decode::<(alloy::sol_types::sol_data::Address, alloy::sol_types::sol_data::Address)>(p, "SWEEP")?;
                let r = map(to);
                if r != account && r != me {
                    return Err(Rejection::new(codes::RECIPIENT, format!("SWEEP to {r}, not you")));
                }
            }
            WRAP | UNWRAP if !router => {}
            other => {
                return Err(Rejection::new(
                    codes::SELECTOR,
                    format!("v4 action 0x{other:02x} isn't one Uniswap's interface uses here"),
                ));
            }
        }
    }
    if !pending_pair_caps.is_empty() {
        // Increases paid without a SETTLE_PAIR (e.g. SETTLE per currency): the currencies are
        // resolved after simulation.
        plan.deferred_position_caps.extend(pending_pair_caps);
    }
    Ok(())
}

fn decode_struct_params<T>(data: &[u8], what: &str) -> Result<T, Rejection>
where
    T: SolValue + From<<<T as SolValue>::SolType as SolType>::RustType>,
    for<'a> <<T as SolValue>::SolType as SolType>::Token<'a>: alloy::sol_types::abi::TokenSeq<'a>,
{
    // Position actions are `abi.encode(field, field, ...)`: the struct's fields as top-level
    // params, not one (offset-prefixed) tuple.
    <T as SolValue>::SolType::abi_decode_params(data).map(T::from).map_err(|e| bad(format!("{what}: {e}")))
}

/// Swap params: the pools' hooks, the input currency and its cap (`amountIn` or `amountInMaximum`).
fn decode_swap(action: u8, p: &[u8], per_hop: bool) -> Result<(Vec<Address>, Address, U256), Rejection> {
    // Swap params are `abi.encode(struct)`: one tuple, offset-prefixed.
    macro_rules! single {
        ($t:ty, $amount:ident, $name:literal) => {{
            let s: $t = decode_struct(p, $name)?;
            let input = if s.zeroForOne { s.poolKey.currency0 } else { s.poolKey.currency1 };
            (vec![s.poolKey.hooks], input, U256::from(s.$amount))
        }};
    }
    macro_rules! multi_in {
        ($t:ty) => {{
            let s: $t = decode_struct(p, "SWAP_EXACT_IN")?;
            (s.path.iter().map(|k| k.hooks).collect(), s.currencyIn, U256::from(s.amountIn))
        }};
    }
    macro_rules! multi_out {
        ($t:ty) => {{
            let s: $t = decode_struct(p, "SWAP_EXACT_OUT")?;
            // Exact output paths run from the input: path[0].intermediateCurrency is paid in.
            let input = s.path.first().map(|k| k.intermediateCurrency).ok_or_else(|| bad("empty v4 path"))?;
            (s.path.iter().map(|k| k.hooks).collect(), input, U256::from(s.amountInMaximum))
        }};
    }
    Ok(match (action, per_hop) {
        (SWAP_EXACT_IN_SINGLE, false) => single!(ExactInputSingleParamsV0, amountIn, "SWAP_EXACT_IN_SINGLE"),
        (SWAP_EXACT_IN_SINGLE, true) => single!(ExactInputSingleParamsV1, amountIn, "SWAP_EXACT_IN_SINGLE"),
        (SWAP_EXACT_OUT_SINGLE, false) => single!(ExactOutputSingleParamsV0, amountInMaximum, "SWAP_EXACT_OUT_SINGLE"),
        (SWAP_EXACT_OUT_SINGLE, true) => single!(ExactOutputSingleParamsV1, amountInMaximum, "SWAP_EXACT_OUT_SINGLE"),
        (SWAP_EXACT_IN, false) => multi_in!(ExactInputParamsV0),
        (SWAP_EXACT_IN, true) => multi_in!(ExactInputParamsV1),
        (SWAP_EXACT_OUT, false) => multi_out!(ExactOutputParamsV0),
        (SWAP_EXACT_OUT, true) => multi_out!(ExactOutputParamsV1),
        _ => unreachable!("only swap actions"),
    })
}

/// Encodes a v4 plan (tests and examples).
pub fn encode_plan(actions: &[u8], params: Vec<Vec<u8>>) -> Vec<u8> {
    (Bytes::from(actions.to_vec()), params.into_iter().map(Bytes::from).collect::<Vec<_>>()).abi_encode_params()
}
