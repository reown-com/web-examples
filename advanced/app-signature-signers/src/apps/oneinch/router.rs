//! Aggregation Router v6 transactions: the classic ("legacy mode") swap paths and the maker's
//! own order maintenance (the router is also the Limit Order Protocol v4).
//!
//! The router's source is verified on each chain's explorer at
//! `0x111111125421cA6dc452d289314280a0f8842A65` (`AggregationRouterV6`, contracts
//! `GenericRouter`, `UnoswapRouter`, `ClipperRouter`, `PermitAndCall`, `OrderMixin`). 1inch's
//! `Address` type is a `uint256` whose low 160 bits are the address and whose high bits are flags,
//! so the bindings below use `uint256` where the router does.
//!
//! | Function | What it does | Checked here |
//! |---|---|---|
//! | `swap(executor, desc, data)` | pulls `desc.amount` of `srcToken` to `srcReceiver`, runs the executor, pays `dstReceiver` at least `minReturnAmount` of `dstToken` | `dstReceiver` is you; executor allowlist (if configured); outflow capped by `amount`; ETH value matches |
//! | `unoswap*`, `unoswapTo*`, `ethUnoswap*`, `ethUnoswapTo*` | 1-3 hops through Uniswap v2/v3-style or Curve pools named in `dex` words | `to` is you; protocol is one of the three; pools must behave like pools in the simulation; outflow capped |
//! | `clipperSwap`, `clipperSwapTo` | a Clipper RFQ trade | recipient is you; `goodUntil` in the future; you receive `outputAmount` |
//! | `permitAndCall(permit, action)` | an ERC-2612 / DAI / Permit2 permit for the router, then one of the swaps above | the permit is yours and for the router; the action is a swap |
//! | `cancelOrder(s)`, `bitsInvalidateForOrder`, `increaseEpoch`, `advanceEpoch` | cancel your own limit / Fusion orders | no value |
//!
//! Refused: `fillOrder*` / `fillContractOrder*` (taking someone else's order, which the 1inch
//! interface doesn't ask users to do), `simulate`, and anything else.

#![allow(missing_docs)]

use {
    super::{Plan, Receive, addresses::ETH_MARKER},
    crate::{
        filters,
        policy::{Rejection, Verdict, codes},
        request::Call,
        simulate::Asset,
    },
    alloy::{
        primitives::{Address, U256},
        sol,
        sol_types::SolCall,
    },
};

sol! {
    struct SwapDescription {
        address srcToken;
        address dstToken;
        address srcReceiver;
        address dstReceiver;
        uint256 amount;
        uint256 minReturnAmount;
        uint256 flags;
    }

    interface IAggregationRouterV6 {
        function swap(address executor, SwapDescription desc, bytes data) external payable returns (uint256 returnAmount, uint256 spentAmount);

        function unoswap(uint256 token, uint256 amount, uint256 minReturn, uint256 dex) external returns (uint256);
        function unoswap2(uint256 token, uint256 amount, uint256 minReturn, uint256 dex, uint256 dex2) external returns (uint256);
        function unoswap3(uint256 token, uint256 amount, uint256 minReturn, uint256 dex, uint256 dex2, uint256 dex3) external returns (uint256);
        function unoswapTo(uint256 to, uint256 token, uint256 amount, uint256 minReturn, uint256 dex) external returns (uint256);
        function unoswapTo2(uint256 to, uint256 token, uint256 amount, uint256 minReturn, uint256 dex, uint256 dex2) external returns (uint256);
        function unoswapTo3(uint256 to, uint256 token, uint256 amount, uint256 minReturn, uint256 dex, uint256 dex2, uint256 dex3) external returns (uint256);
        function ethUnoswap(uint256 minReturn, uint256 dex) external payable returns (uint256);
        function ethUnoswap2(uint256 minReturn, uint256 dex, uint256 dex2) external payable returns (uint256);
        function ethUnoswap3(uint256 minReturn, uint256 dex, uint256 dex2, uint256 dex3) external payable returns (uint256);
        function ethUnoswapTo(uint256 to, uint256 minReturn, uint256 dex) external payable returns (uint256);
        function ethUnoswapTo2(uint256 to, uint256 minReturn, uint256 dex, uint256 dex2) external payable returns (uint256);
        function ethUnoswapTo3(uint256 to, uint256 minReturn, uint256 dex, uint256 dex2, uint256 dex3) external payable returns (uint256);

        function clipperSwap(address clipperExchange, uint256 srcToken, address dstToken, uint256 inputAmount, uint256 outputAmount, uint256 goodUntil, bytes32 r, bytes32 vs) external payable returns (uint256);
        function clipperSwapTo(address clipperExchange, address recipient, uint256 srcToken, address dstToken, uint256 inputAmount, uint256 outputAmount, uint256 goodUntil, bytes32 r, bytes32 vs) external payable returns (uint256);

        function permitAndCall(bytes permit, bytes action) external payable;

        function cancelOrder(uint256 makerTraits, bytes32 orderHash) external;
        function cancelOrders(uint256[] makerTraits, bytes32[] orderHashes) external;
        function bitsInvalidateForOrder(uint256 makerTraits, uint256 additionalMask) external;
        function increaseEpoch(uint96 series) external;
        function advanceEpoch(uint96 series, uint256 amount) external;
    }
}

use IAggregationRouterV6 as R;

/// `GenericRouter` flags.
pub const PARTIAL_FILL: U256 = U256::from_limbs([1, 0, 0, 0]);
pub const REQUIRES_EXTRA_ETH: U256 = U256::from_limbs([2, 0, 0, 0]);
/// `ProtocolLib`: the protocol sits in the top 3 bits of a `dex` word.
const PROTOCOL_OFFSET: usize = 253;
/// Longest a Clipper quote (`goodUntil`) may be ahead.
pub const MAX_CLIPPER_QUOTE: u64 = 24 * 3600;
/// Longest the deadline of a permit inside `permitAndCall` may be ahead.
pub const MAX_PERMIT_DEADLINE: u64 = 7 * 24 * 3600;

fn reject(code: &'static str, msg: impl Into<String>) -> Rejection {
    Rejection::new(code, msg)
}

/// The address in the low 160 bits of a 1inch `Address` word.
pub fn low_address(w: U256) -> Address {
    Address::from_word(w.into())
}

/// A `dex` word: the pool it names, after checking the protocol is one the router knows.
pub fn dex_pool(dex: U256) -> Result<Address, Rejection> {
    let protocol: U256 = dex >> PROTOCOL_OFFSET;
    // UniswapV2 = 0, UniswapV3 = 1, Curve = 2 (`ProtocolLib.Protocol`).
    if protocol > U256::from(2) {
        return Err(reject(codes::MALFORMED, format!("unknown unoswap protocol {protocol}")));
    }
    Ok(low_address(dex))
}

/// The router call `call` (to the router), decoded and checked into `plan`.
pub fn inspect(plan: &mut Plan<'_>, call: &Call) -> Verdict {
    inspect_inner(plan, call, true)
}

fn inspect_inner(plan: &mut Plan<'_>, call: &Call, top_level: bool) -> Verdict {
    let Some(sel) = call.selector() else {
        return Err(reject(codes::SELECTOR, "a router call without a selector"));
    };
    let data = &call.data;
    let malformed = |e: alloy::sol_types::Error| reject(codes::MALFORMED, format!("router calldata: {e}"));
    match sel {
        R::swapCall::SELECTOR => generic_swap(plan, call, R::swapCall::abi_decode(data).map_err(malformed)?),
        R::unoswapCall::SELECTOR => {
            let c = R::unoswapCall::abi_decode(data).map_err(malformed)?;
            unoswap(plan, call, None, Some((c.token, c.amount)), c.minReturn, &[c.dex])
        }
        R::unoswap2Call::SELECTOR => {
            let c = R::unoswap2Call::abi_decode(data).map_err(malformed)?;
            unoswap(plan, call, None, Some((c.token, c.amount)), c.minReturn, &[c.dex, c.dex2])
        }
        R::unoswap3Call::SELECTOR => {
            let c = R::unoswap3Call::abi_decode(data).map_err(malformed)?;
            unoswap(plan, call, None, Some((c.token, c.amount)), c.minReturn, &[c.dex, c.dex2, c.dex3])
        }
        R::unoswapToCall::SELECTOR => {
            let c = R::unoswapToCall::abi_decode(data).map_err(malformed)?;
            unoswap(plan, call, Some(c.to), Some((c.token, c.amount)), c.minReturn, &[c.dex])
        }
        R::unoswapTo2Call::SELECTOR => {
            let c = R::unoswapTo2Call::abi_decode(data).map_err(malformed)?;
            unoswap(plan, call, Some(c.to), Some((c.token, c.amount)), c.minReturn, &[c.dex, c.dex2])
        }
        R::unoswapTo3Call::SELECTOR => {
            let c = R::unoswapTo3Call::abi_decode(data).map_err(malformed)?;
            unoswap(plan, call, Some(c.to), Some((c.token, c.amount)), c.minReturn, &[c.dex, c.dex2, c.dex3])
        }
        R::ethUnoswapCall::SELECTOR => {
            let c = R::ethUnoswapCall::abi_decode(data).map_err(malformed)?;
            unoswap(plan, call, None, None, c.minReturn, &[c.dex])
        }
        R::ethUnoswap2Call::SELECTOR => {
            let c = R::ethUnoswap2Call::abi_decode(data).map_err(malformed)?;
            unoswap(plan, call, None, None, c.minReturn, &[c.dex, c.dex2])
        }
        R::ethUnoswap3Call::SELECTOR => {
            let c = R::ethUnoswap3Call::abi_decode(data).map_err(malformed)?;
            unoswap(plan, call, None, None, c.minReturn, &[c.dex, c.dex2, c.dex3])
        }
        R::ethUnoswapToCall::SELECTOR => {
            let c = R::ethUnoswapToCall::abi_decode(data).map_err(malformed)?;
            unoswap(plan, call, Some(c.to), None, c.minReturn, &[c.dex])
        }
        R::ethUnoswapTo2Call::SELECTOR => {
            let c = R::ethUnoswapTo2Call::abi_decode(data).map_err(malformed)?;
            unoswap(plan, call, Some(c.to), None, c.minReturn, &[c.dex, c.dex2])
        }
        R::ethUnoswapTo3Call::SELECTOR => {
            let c = R::ethUnoswapTo3Call::abi_decode(data).map_err(malformed)?;
            unoswap(plan, call, Some(c.to), None, c.minReturn, &[c.dex, c.dex2, c.dex3])
        }
        R::clipperSwapCall::SELECTOR => {
            let c = R::clipperSwapCall::abi_decode(data).map_err(malformed)?;
            clipper(plan, call, c.clipperExchange, plan.account, c.srcToken, c.dstToken, c.inputAmount, c.outputAmount, c.goodUntil)
        }
        R::clipperSwapToCall::SELECTOR => {
            let c = R::clipperSwapToCall::abi_decode(data).map_err(malformed)?;
            clipper(plan, call, c.clipperExchange, c.recipient, c.srcToken, c.dstToken, c.inputAmount, c.outputAmount, c.goodUntil)
        }
        R::permitAndCallCall::SELECTOR if top_level => {
            let c = R::permitAndCallCall::abi_decode(data).map_err(malformed)?;
            check_permit(plan, &c.permit)?;
            let inner = Call { to: call.to, data: c.action, value: call.value };
            if !is_swap(&inner) {
                return Err(reject(codes::SELECTOR, "permitAndCall may only wrap a swap"));
            }
            // The action runs by delegatecall into the router itself, with this call's value.
            inspect_inner(plan, &inner, false)
        }
        R::cancelOrderCall::SELECTOR
        | R::cancelOrdersCall::SELECTOR
        | R::bitsInvalidateForOrderCall::SELECTOR
        | R::increaseEpochCall::SELECTOR
        | R::advanceEpochCall::SELECTOR
            if top_level =>
        {
            // These only ever invalidate the sender's own orders (`msg.sender` is the maker).
            filters::no_value(call)?;
            plan.note("cancel your own 1inch orders");
            Ok(())
        }
        other => Err(reject(
            codes::SELECTOR,
            format!("1inch router function 0x{} isn't one the 1inch interface asks users to call", alloy::hex::encode(other)),
        )),
    }
}

fn is_swap(call: &Call) -> bool {
    call.selector().is_some_and(|s| {
        [
            R::swapCall::SELECTOR,
            R::unoswapCall::SELECTOR,
            R::unoswap2Call::SELECTOR,
            R::unoswap3Call::SELECTOR,
            R::unoswapToCall::SELECTOR,
            R::unoswapTo2Call::SELECTOR,
            R::unoswapTo3Call::SELECTOR,
            R::ethUnoswapCall::SELECTOR,
            R::ethUnoswap2Call::SELECTOR,
            R::ethUnoswap3Call::SELECTOR,
            R::ethUnoswapToCall::SELECTOR,
            R::ethUnoswapTo2Call::SELECTOR,
            R::ethUnoswapTo3Call::SELECTOR,
            R::clipperSwapCall::SELECTOR,
            R::clipperSwapToCall::SELECTOR,
        ]
        .contains(&s)
    })
}

fn is_eth(token: Address) -> bool {
    token == Address::ZERO || token == ETH_MARKER
}

fn asset_of(token: Address) -> Asset {
    if is_eth(token) { Asset::Native } else { Asset::Erc20 { token } }
}

/// `GenericRouter.swap`: an executor runs an arbitrary route, the router checks the result.
fn generic_swap(plan: &mut Plan<'_>, call: &Call, c: R::swapCall) -> Verdict {
    let desc = &c.desc;
    if !plan.cfg.executors.is_empty() && !plan.cfg.executors.contains(&c.executor) {
        return Err(reject("oneinch_unknown_executor", format!("executor {} isn't one of 1inch's", c.executor)));
    }
    if desc.dstReceiver != Address::ZERO {
        filters::recipient(plan.account, desc.dstReceiver, &[], "swap dstReceiver")?;
    }
    if desc.minReturnAmount.is_zero() {
        return Err(reject(codes::UNEXPECTED_FLOW, "a swap without a minimum return"));
    }
    let extra_eth = desc.flags & REQUIRES_EXTRA_ETH != U256::ZERO;
    if is_eth(desc.srcToken) {
        if extra_eth {
            if call.value <= desc.amount {
                return Err(reject(codes::VALUE, "the swap needs more ETH than it sends"));
            }
        } else if call.value != desc.amount {
            return Err(reject(codes::VALUE, format!("the swap sends {} wei for an amount of {}", call.value, desc.amount)));
        }
        plan.spend(Asset::Native, call.value);
    } else {
        if !extra_eth {
            filters::no_value(call)?;
        } else {
            plan.spend(Asset::Native, call.value);
        }
        plan.spend(Asset::Erc20 { token: desc.srcToken }, desc.amount);
    }
    let receive = if desc.flags & PARTIAL_FILL != U256::ZERO {
        // A partial fill scales the minimum with what was spent; the router enforces the ratio.
        U256::from(1)
    } else {
        desc.minReturnAmount
    };
    plan.checks.receives.push(Receive::Asset { asset: asset_of(desc.dstToken), min: receive });
    // The executor and the router may keep dust (1inch's gas optimisation); anything
    // else that gains value must be a venue that also pays something out.
    plan.checks.dust_ok.extend([c.executor, plan.d.router]);
    plan.checks.any_venue = true;
    plan.note(format!(
        "swap {} of {} for at least {} of {} through executor {}",
        desc.amount, desc.srcToken, desc.minReturnAmount, desc.dstToken, c.executor
    ));
    Ok(())
}

/// `UnoswapRouter`: 1-3 hops through pools named in the calldata.
fn unoswap(
    plan: &mut Plan<'_>,
    call: &Call,
    to: Option<U256>,
    input: Option<(U256, U256)>,
    min_return: U256,
    dexes: &[U256],
) -> Verdict {
    if let Some(to) = to {
        filters::recipient(plan.account, low_address(to), &[], "unoswap recipient")?;
    }
    match input {
        Some((token, amount)) => {
            filters::no_value(call)?;
            plan.spend(Asset::Erc20 { token: low_address(token) }, amount);
        }
        None => {
            if call.value.is_zero() {
                return Err(reject(codes::VALUE, "an ETH swap without ETH"));
            }
            plan.spend(Asset::Native, call.value);
        }
    }
    for dex in dexes {
        let pool = dex_pool(*dex)?;
        plan.checks.pools.insert(pool);
    }
    plan.checks.dust_ok.insert(plan.d.router);
    plan.checks.receives.push(Receive::Any { min: min_return.max(U256::from(1)) });
    plan.note(format!("unoswap through {} pool(s), at least {min_return} out", dexes.len()));
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn clipper(
    plan: &mut Plan<'_>,
    call: &Call,
    exchange: Address,
    recipient: Address,
    src: U256,
    dst: Address,
    input: U256,
    output: U256,
    good_until: U256,
) -> Verdict {
    filters::recipient(plan.account, recipient, &[], "Clipper recipient")?;
    filters::deadline(plan.now, good_until, MAX_CLIPPER_QUOTE, "Clipper goodUntil")?;
    let src = low_address(src);
    if src == Address::ZERO {
        if call.value != input {
            return Err(reject(codes::VALUE, "the ETH sent isn't the Clipper input amount"));
        }
        plan.spend(Asset::Native, input);
    } else {
        filters::no_value(call)?;
        plan.spend(Asset::Erc20 { token: src }, input);
    }
    plan.checks.pools.insert(exchange);
    plan.checks.dust_ok.insert(plan.d.router);
    plan.checks.receives.push(Receive::Asset { asset: asset_of(dst), min: output });
    plan.note(format!("Clipper trade of {input} {src} for {output} {dst}"));
    Ok(())
}

/// The `permit` of `permitAndCall`: `token (20 bytes) ‖ permit arguments`, in the formats
/// `SafeERC20.tryPermit` reads. Compact formats use the sender as owner and the router as
/// spender; the full formats must name you and the router.
fn check_permit(plan: &mut Plan<'_>, permit: &[u8]) -> Verdict {
    if permit.len() < 20 {
        return Err(reject(codes::MALFORMED, "permit without a token"));
    }
    let args = &permit[20..];
    let word = |i: usize| U256::from_be_slice(&args[i * 32..(i + 1) * 32]);
    let (owner, spender, deadline) = match args.len() {
        // IERC20Permit / IDaiLikePermit / Permit2, compact: owner = sender, spender = router.
        100 | 72 | 96 => (plan.account, plan.d.router, None),
        // IERC20Permit.permit(owner, spender, value, deadline, v, r, s).
        224 => (low_address(word(0)), low_address(word(1)), Some(word(3))),
        // IDaiLikePermit.permit(holder, spender, nonce, expiry, allowed, v, r, s).
        256 => (low_address(word(0)), low_address(word(1)), Some(word(3))),
        // IPermit2.permit(owner, PermitSingle{details{token, amount, expiration, nonce}, spender, sigDeadline}, sig).
        352 => (low_address(word(0)), low_address(word(5)), Some(word(6))),
        n => return Err(reject(codes::MALFORMED, format!("permit of {n} bytes isn't a format the router reads"))),
    };
    if owner != plan.account {
        return Err(reject(codes::RECIPIENT, format!("the permit is {owner}'s, not yours")));
    }
    if spender != plan.d.router {
        return Err(reject(codes::APPROVAL, format!("the permit is for {spender}, not the 1inch router")));
    }
    if let Some(d) = deadline {
        // DAI's expiry 0 never expires: refused like any deadline that has passed.
        filters::deadline(plan.now, d, MAX_PERMIT_DEADLINE, "permit deadline")?;
    }
    plan.note("permit for the 1inch router");
    Ok(())
}
