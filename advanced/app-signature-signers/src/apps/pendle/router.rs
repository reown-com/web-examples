//! Pendle Router V4 calls: every action facet function a wallet sends, decoded, with what it may
//! take from the user and the least it must return.

use {
    super::{
        addresses::{Book, PENDLE_SWAP, REFLECTOR},
        markets::Market,
        swap::{self, IPendleRouter, TokenInput, TokenOutput, asset, reject},
    },
    crate::{
        policy::{Rejection, Verdict, codes},
        simulate::Asset,
    },
    alloy::{
        primitives::{Address, Bytes, U256},
        sol_types::SolCall,
    },
};


/// Where a router call runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Sent by the user.
    Direct,
    /// Inside `multicall`: as `Direct`, but no further batch.
    InBatch,
    /// `callAndReflect`'s self calls: may pay the reflector, which hands it to the reflected call.
    SelfCall,
    /// `callAndReflect`'s reflected call: the reflector spends what it holds, for the user.
    Reflected,
}

/// What a router call does to the user.
#[derive(Debug, Default)]
pub struct Effects {
    /// Most of each asset it may take.
    pub spend: Vec<(Asset, U256)>,
    /// Native token it takes (must equal the transaction's value).
    pub native_in: U256,
    /// Least of each asset the user must receive.
    pub mins: Vec<(Asset, U256)>,
    pub notes: Vec<String>,
}

pub struct Cx<'a> {
    pub chain_id: u64,
    pub account: Address,
    pub wrapped_native: Address,
    pub book: &'a Book,
}

struct Acc<'a, 'b> {
    cx: &'a Cx<'b>,
    mode: Mode,
    to_user: bool,
    fx: Effects,
}

impl Acc<'_, '_> {
    fn market(&self, a: Address) -> Result<Market, Rejection> {
        self.cx
            .book
            .market(self.cx.chain_id, a)
            .ok_or_else(|| reject("pendle_unknown_market", format!("{a} isn't a Pendle market on this chain")))
    }

    fn by_sy(&self, a: Address) -> Result<Market, Rejection> {
        self.cx.book.by_sy(self.cx.chain_id, a).ok_or_else(|| reject("pendle_unknown_market", format!("{a} isn't a Pendle SY")))
    }

    fn by_yt(&self, a: Address) -> Result<Market, Rejection> {
        self.cx.book.by_yt(self.cx.chain_id, a).ok_or_else(|| reject("pendle_unknown_market", format!("{a} isn't a Pendle YT")))
    }

    fn receiver(&mut self, r: Address) -> Verdict {
        self.to_user = r == self.cx.account;
        if self.to_user || (self.mode == Mode::SelfCall && r == REFLECTOR) {
            Ok(())
        } else {
            Err(reject(codes::RECIPIENT, format!("the output goes to {r}, not you")))
        }
    }

    fn spend(&mut self, token: Address, amount: U256) {
        if self.mode != Mode::Reflected {
            self.fx.spend.push((asset(token), amount));
        }
    }

    fn input(&mut self, inp: &TokenInput) -> Verdict {
        swap::check_input(inp, self.cx.wrapped_native)?;
        if inp.tokenIn.is_zero() {
            if self.mode == Mode::Reflected {
                return Err(reject(codes::VALUE, "a reflected call can't spend the native token"));
            }
            self.fx.native_in += inp.netTokenIn;
        }
        self.spend(inp.tokenIn, inp.netTokenIn);
        Ok(())
    }

    fn output(&mut self, out: &TokenOutput) -> Result<(Address, U256), Rejection> {
        swap::check_output(out, self.cx.wrapped_native)?;
        Ok((out.tokenOut, out.minTokenOut))
    }

    /// The outputs and their minimums: at least one must be bounded.
    fn outputs(&mut self, mins: &[(Address, U256)]) -> Verdict {
        if !self.to_user {
            return Ok(());
        }
        if mins.iter().all(|(_, m)| m.is_zero()) {
            return Err(reject("pendle_no_minimum", "a swap with no minimum output can return nothing"));
        }
        self.fx.mins.extend(mins.iter().filter(|(_, m)| !m.is_zero()).map(|(t, m)| (asset(*t), *m)));
        Ok(())
    }

    fn note(&mut self, s: String) {
        self.fx.notes.push(s);
    }
}

fn decode<C: SolCall>(data: &[u8]) -> Result<C, Rejection> {
    let c = C::abi_decode(data).map_err(|e| reject(codes::MALFORMED, format!("router calldata: {e}")))?;
    if c.abi_encode() != data {
        return Err(reject(codes::MALFORMED, "router calldata isn't in canonical form"));
    }
    Ok(c)
}

/// Decodes and checks one router call.
pub fn check(cx: &Cx<'_>, data: &[u8], mode: Mode) -> Result<Effects, Rejection> {
    use IPendleRouter as R;
    let mut a = Acc { cx, mode, to_user: false, fx: Effects::default() };
    let sel: [u8; 4] = data.get(..4).and_then(|s| s.try_into().ok()).ok_or_else(|| reject(codes::MALFORMED, "no selector"))?;
    macro_rules! is {
        ($c:ident) => {
            sel == R::$c::SELECTOR
        };
    }
    // Swaps: PT and YT.
    if is!(swapExactTokenForPtCall) || is!(swapExactTokenForPtSimpleCall) {
        let (receiver, market, min, input, limit) = if is!(swapExactTokenForPtCall) {
            let c: R::swapExactTokenForPtCall = decode(data)?;
            (c.receiver, c.market, c.minPtOut, c.input, Some(c.limit))
        } else {
            let c: R::swapExactTokenForPtSimpleCall = decode(data)?;
            (c.receiver, c.market, c.minPtOut, c.input, None)
        };
        let m = a.market(market)?;
        a.receiver(receiver)?;
        a.input(&input)?;
        limit.map(|l| swap::check_limit(&l, m.yt)).transpose()?;
        a.outputs(&[(m.pt, min)])?;
        a.note(format!("buy PT of market {market} with {} {}", input.netTokenIn, input.tokenIn));
    } else if is!(swapExactTokenForYtCall) || is!(swapExactTokenForYtSimpleCall) {
        let (receiver, market, min, input, limit) = if is!(swapExactTokenForYtCall) {
            let c: R::swapExactTokenForYtCall = decode(data)?;
            (c.receiver, c.market, c.minYtOut, c.input, Some(c.limit))
        } else {
            let c: R::swapExactTokenForYtSimpleCall = decode(data)?;
            (c.receiver, c.market, c.minYtOut, c.input, None)
        };
        let m = a.market(market)?;
        a.receiver(receiver)?;
        a.input(&input)?;
        limit.map(|l| swap::check_limit(&l, m.yt)).transpose()?;
        a.outputs(&[(m.yt, min)])?;
        a.note(format!("buy YT of market {market} with {} {}", input.netTokenIn, input.tokenIn));
    } else if is!(swapExactSyForPtCall) || is!(swapExactSyForPtSimpleCall) || is!(swapExactSyForYtCall) || is!(swapExactSyForYtSimpleCall) {
        let (receiver, market, sy_in, min, limit, yt) = if is!(swapExactSyForPtCall) {
            let c: R::swapExactSyForPtCall = decode(data)?;
            (c.receiver, c.market, c.exactSyIn, c.minPtOut, Some(c.limit), false)
        } else if is!(swapExactSyForPtSimpleCall) {
            let c: R::swapExactSyForPtSimpleCall = decode(data)?;
            (c.receiver, c.market, c.exactSyIn, c.minPtOut, None, false)
        } else if is!(swapExactSyForYtCall) {
            let c: R::swapExactSyForYtCall = decode(data)?;
            (c.receiver, c.market, c.exactSyIn, c.minYtOut, Some(c.limit), true)
        } else {
            let c: R::swapExactSyForYtSimpleCall = decode(data)?;
            (c.receiver, c.market, c.exactSyIn, c.minYtOut, None, true)
        };
        let m = a.market(market)?;
        a.receiver(receiver)?;
        a.spend(m.sy, sy_in);
        limit.map(|l| swap::check_limit(&l, m.yt)).transpose()?;
        a.outputs(&[(if yt { m.yt } else { m.pt }, min)])?;
        a.note(format!("buy {} of market {market} with {sy_in} SY", if yt { "YT" } else { "PT" }));
    } else if is!(swapExactPtForTokenCall) || is!(swapExactYtForTokenCall) {
        let (receiver, market, amount, output, limit, yt) = if is!(swapExactPtForTokenCall) {
            let c: R::swapExactPtForTokenCall = decode(data)?;
            (c.receiver, c.market, c.exactPtIn, c.output, c.limit, false)
        } else {
            let c: R::swapExactYtForTokenCall = decode(data)?;
            (c.receiver, c.market, c.exactYtIn, c.output, c.limit, true)
        };
        let m = a.market(market)?;
        a.receiver(receiver)?;
        a.spend(if yt { m.yt } else { m.pt }, amount);
        swap::check_limit(&limit, m.yt)?;
        let out = a.output(&output)?;
        a.outputs(&[out])?;
        a.note(format!("sell {amount} {} of market {market} for {}", if yt { "YT" } else { "PT" }, out.0));
    } else if is!(swapExactPtForSyCall) || is!(swapExactYtForSyCall) {
        let (receiver, market, amount, min, limit, yt) = if is!(swapExactPtForSyCall) {
            let c: R::swapExactPtForSyCall = decode(data)?;
            (c.receiver, c.market, c.exactPtIn, c.minSyOut, c.limit, false)
        } else {
            let c: R::swapExactYtForSyCall = decode(data)?;
            (c.receiver, c.market, c.exactYtIn, c.minSyOut, c.limit, true)
        };
        let m = a.market(market)?;
        a.receiver(receiver)?;
        a.spend(if yt { m.yt } else { m.pt }, amount);
        swap::check_limit(&limit, m.yt)?;
        a.outputs(&[(m.sy, min)])?;
        a.note(format!("sell {amount} {} of market {market} for SY", if yt { "YT" } else { "PT" }));
    }
    // Liquidity.
    else if is!(addLiquidityDualTokenAndPtCall) {
        let c: R::addLiquidityDualTokenAndPtCall = decode(data)?;
        let m = a.market(c.market)?;
        a.receiver(c.receiver)?;
        a.input(&c.input)?;
        a.spend(m.pt, c.netPtDesired);
        a.outputs(&[(m.market, c.minLpOut)])?;
        a.note(format!("add liquidity to market {}", c.market));
    } else if is!(addLiquidityDualSyAndPtCall) {
        let c: R::addLiquidityDualSyAndPtCall = decode(data)?;
        let m = a.market(c.market)?;
        a.receiver(c.receiver)?;
        a.spend(m.sy, c.netSyDesired);
        a.spend(m.pt, c.netPtDesired);
        a.outputs(&[(m.market, c.minLpOut)])?;
        a.note(format!("add liquidity to market {}", c.market));
    } else if is!(addLiquiditySinglePtCall) || is!(addLiquiditySinglePtSimpleCall) {
        let (receiver, market, pt_in, min, limit) = if is!(addLiquiditySinglePtCall) {
            let c: R::addLiquiditySinglePtCall = decode(data)?;
            (c.receiver, c.market, c.netPtIn, c.minLpOut, Some(c.limit))
        } else {
            let c: R::addLiquiditySinglePtSimpleCall = decode(data)?;
            (c.receiver, c.market, c.netPtIn, c.minLpOut, None)
        };
        let m = a.market(market)?;
        a.receiver(receiver)?;
        a.spend(m.pt, pt_in);
        limit.map(|l| swap::check_limit(&l, m.yt)).transpose()?;
        a.outputs(&[(m.market, min)])?;
        a.note(format!("add liquidity to market {market} with {pt_in} PT"));
    } else if is!(addLiquiditySingleTokenCall) || is!(addLiquiditySingleTokenSimpleCall) {
        let (receiver, market, min, input, limit) = if is!(addLiquiditySingleTokenCall) {
            let c: R::addLiquiditySingleTokenCall = decode(data)?;
            (c.receiver, c.market, c.minLpOut, c.input, Some(c.limit))
        } else {
            let c: R::addLiquiditySingleTokenSimpleCall = decode(data)?;
            (c.receiver, c.market, c.minLpOut, c.input, None)
        };
        let m = a.market(market)?;
        a.receiver(receiver)?;
        a.input(&input)?;
        limit.map(|l| swap::check_limit(&l, m.yt)).transpose()?;
        a.outputs(&[(m.market, min)])?;
        a.note(format!("add liquidity to market {market} with {} {}", input.netTokenIn, input.tokenIn));
    } else if is!(addLiquiditySingleSyCall) || is!(addLiquiditySingleSySimpleCall) {
        let (receiver, market, sy_in, min, limit) = if is!(addLiquiditySingleSyCall) {
            let c: R::addLiquiditySingleSyCall = decode(data)?;
            (c.receiver, c.market, c.netSyIn, c.minLpOut, Some(c.limit))
        } else {
            let c: R::addLiquiditySingleSySimpleCall = decode(data)?;
            (c.receiver, c.market, c.netSyIn, c.minLpOut, None)
        };
        let m = a.market(market)?;
        a.receiver(receiver)?;
        a.spend(m.sy, sy_in);
        limit.map(|l| swap::check_limit(&l, m.yt)).transpose()?;
        a.outputs(&[(m.market, min)])?;
        a.note(format!("add liquidity to market {market} with {sy_in} SY"));
    } else if is!(addLiquiditySingleTokenKeepYtCall) {
        let c: R::addLiquiditySingleTokenKeepYtCall = decode(data)?;
        let m = a.market(c.market)?;
        a.receiver(c.receiver)?;
        a.input(&c.input)?;
        a.outputs(&[(m.market, c.minLpOut), (m.yt, c.minYtOut)])?;
        a.note(format!("add liquidity to market {} keeping YT", c.market));
    } else if is!(addLiquiditySingleSyKeepYtCall) {
        let c: R::addLiquiditySingleSyKeepYtCall = decode(data)?;
        let m = a.market(c.market)?;
        a.receiver(c.receiver)?;
        a.spend(m.sy, c.netSyIn);
        a.outputs(&[(m.market, c.minLpOut), (m.yt, c.minYtOut)])?;
        a.note(format!("add liquidity to market {} keeping YT", c.market));
    } else if is!(removeLiquidityDualTokenAndPtCall) {
        let c: R::removeLiquidityDualTokenAndPtCall = decode(data)?;
        let m = a.market(c.market)?;
        a.receiver(c.receiver)?;
        a.spend(m.market, c.netLpToRemove);
        let out = a.output(&c.output)?;
        a.outputs(&[out, (m.pt, c.minPtOut)])?;
        a.note(format!("remove {} liquidity from market {}", c.netLpToRemove, c.market));
    } else if is!(removeLiquidityDualSyAndPtCall) {
        let c: R::removeLiquidityDualSyAndPtCall = decode(data)?;
        let m = a.market(c.market)?;
        a.receiver(c.receiver)?;
        a.spend(m.market, c.netLpToRemove);
        a.outputs(&[(m.sy, c.minSyOut), (m.pt, c.minPtOut)])?;
        a.note(format!("remove {} liquidity from market {}", c.netLpToRemove, c.market));
    } else if is!(removeLiquiditySinglePtCall) || is!(removeLiquiditySinglePtSimpleCall) {
        let (receiver, market, lp, min, limit) = if is!(removeLiquiditySinglePtCall) {
            let c: R::removeLiquiditySinglePtCall = decode(data)?;
            (c.receiver, c.market, c.netLpToRemove, c.minPtOut, Some(c.limit))
        } else {
            let c: R::removeLiquiditySinglePtSimpleCall = decode(data)?;
            (c.receiver, c.market, c.netLpToRemove, c.minPtOut, None)
        };
        let m = a.market(market)?;
        a.receiver(receiver)?;
        a.spend(m.market, lp);
        limit.map(|l| swap::check_limit(&l, m.yt)).transpose()?;
        a.outputs(&[(m.pt, min)])?;
        a.note(format!("remove {lp} liquidity from market {market} to PT"));
    } else if is!(removeLiquiditySingleTokenCall) {
        let c: R::removeLiquiditySingleTokenCall = decode(data)?;
        let m = a.market(c.market)?;
        a.receiver(c.receiver)?;
        a.spend(m.market, c.netLpToRemove);
        swap::check_limit(&c.limit, m.yt)?;
        let out = a.output(&c.output)?;
        a.outputs(&[out])?;
        a.note(format!("remove {} liquidity from market {} to {}", c.netLpToRemove, c.market, out.0));
    } else if is!(removeLiquiditySingleSyCall) {
        let c: R::removeLiquiditySingleSyCall = decode(data)?;
        let m = a.market(c.market)?;
        a.receiver(c.receiver)?;
        a.spend(m.market, c.netLpToRemove);
        swap::check_limit(&c.limit, m.yt)?;
        a.outputs(&[(m.sy, c.minSyOut)])?;
        a.note(format!("remove {} liquidity from market {} to SY", c.netLpToRemove, c.market));
    }
    // Mint and redeem.
    else if is!(mintSyFromTokenCall) {
        let c: R::mintSyFromTokenCall = decode(data)?;
        let m = a.by_sy(c.SY)?;
        a.receiver(c.receiver)?;
        a.input(&c.input)?;
        a.outputs(&[(m.sy, c.minSyOut)])?;
        a.note(format!("mint SY {}", c.SY));
    } else if is!(redeemSyToTokenCall) {
        let c: R::redeemSyToTokenCall = decode(data)?;
        let m = a.by_sy(c.SY)?;
        a.receiver(c.receiver)?;
        a.spend(m.sy, c.netSyIn);
        let out = a.output(&c.output)?;
        a.outputs(&[out])?;
        a.note(format!("redeem {} SY {} to {}", c.netSyIn, c.SY, out.0));
    } else if is!(mintPyFromTokenCall) {
        let c: R::mintPyFromTokenCall = decode(data)?;
        let m = a.by_yt(c.YT)?;
        a.receiver(c.receiver)?;
        a.input(&c.input)?;
        a.outputs(&[(m.pt, c.minPyOut), (m.yt, c.minPyOut)])?;
        a.note(format!("mint PT and YT {}", c.YT));
    } else if is!(mintPyFromSyCall) {
        let c: R::mintPyFromSyCall = decode(data)?;
        let m = a.by_yt(c.YT)?;
        a.receiver(c.receiver)?;
        a.spend(m.sy, c.netSyIn);
        a.outputs(&[(m.pt, c.minPyOut), (m.yt, c.minPyOut)])?;
        a.note(format!("mint PT and YT {} from SY", c.YT));
    } else if is!(redeemPyToTokenCall) {
        let c: R::redeemPyToTokenCall = decode(data)?;
        let m = a.by_yt(c.YT)?;
        a.receiver(c.receiver)?;
        // Before expiry, PT and YT are burned together; after, PT alone.
        a.spend(m.pt, c.netPyIn);
        a.spend(m.yt, c.netPyIn);
        let out = a.output(&c.output)?;
        a.outputs(&[out])?;
        a.note(format!("redeem {} PT/YT {} to {}", c.netPyIn, c.YT, out.0));
    } else if is!(redeemPyToSyCall) {
        let c: R::redeemPyToSyCall = decode(data)?;
        let m = a.by_yt(c.YT)?;
        a.receiver(c.receiver)?;
        a.spend(m.pt, c.netPyIn);
        a.spend(m.yt, c.netPyIn);
        a.outputs(&[(m.sy, c.minSyOut)])?;
        a.note(format!("redeem {} PT/YT {} to SY", c.netPyIn, c.YT));
    } else if is!(swapTokenToTokenViaSyCall) {
        let c: R::swapTokenToTokenViaSyCall = decode(data)?;
        a.by_sy(c.SY)?;
        a.receiver(c.receiver)?;
        a.input(&c.input)?;
        a.outputs(&[(c.tokenRedeemSy, c.minTokenOut)])?;
        a.note(format!("swap {} {} to {} through SY {}", c.input.netTokenIn, c.input.tokenIn, c.tokenRedeemSy, c.SY));
    } else if is!(exitPreExpToTokenCall) || is!(exitPreExpToSyCall) {
        let (receiver, market, pt, yt, lp, out, limit) = if is!(exitPreExpToTokenCall) {
            let c: R::exitPreExpToTokenCall = decode(data)?;
            let out = a.output(&c.output)?;
            (c.receiver, c.market, c.netPtIn, c.netYtIn, c.netLpIn, out, c.limit)
        } else {
            let c: R::exitPreExpToSyCall = decode(data)?;
            let m = a.market(c.market)?;
            (c.receiver, c.market, c.netPtIn, c.netYtIn, c.netLpIn, (m.sy, c.minSyOut), c.limit)
        };
        let m = a.market(market)?;
        a.receiver(receiver)?;
        a.spend(m.pt, pt);
        a.spend(m.yt, yt);
        a.spend(m.market, lp);
        swap::check_limit(&limit, m.yt)?;
        a.outputs(&[out])?;
        a.note(format!("exit market {market} to {}", out.0));
    } else if is!(exitPostExpToTokenCall) || is!(exitPostExpToSyCall) {
        let (receiver, market, pt, lp, out) = if is!(exitPostExpToTokenCall) {
            let c: R::exitPostExpToTokenCall = decode(data)?;
            let out = a.output(&c.output)?;
            (c.receiver, c.market, c.netPtIn, c.netLpIn, out)
        } else {
            let c: R::exitPostExpToSyCall = decode(data)?;
            let m = a.market(c.market)?;
            (c.receiver, c.market, c.netPtIn, c.netLpIn, (m.sy, c.minSyOut))
        };
        let m = a.market(market)?;
        a.receiver(receiver)?;
        a.spend(m.pt, pt);
        a.spend(m.market, lp);
        a.outputs(&[out])?;
        a.note(format!("exit expired market {market} to {}", out.0));
    }
    // Claims: always the caller's own.
    else if is!(redeemDueInterestAndRewardsCall) {
        let c: R::redeemDueInterestAndRewardsCall = decode(data)?;
        if c.user != cx.account {
            return Err(reject(codes::RECIPIENT, "claims someone else's interest and rewards"));
        }
        claims(&a, &c.sys, c.yts.iter().copied(), &c.markets)?;
        a.note("claim interest and rewards".into());
    } else if is!(redeemDueInterestAndRewardsV2Call) {
        let c: R::redeemDueInterestAndRewardsV2Call = decode(data)?;
        claims(&a, &c.SYs, c.YTs.iter().map(|y| y.yt), &c.markets)?;
        if !(c.pendleSwap.is_zero() || c.pendleSwap == PENDLE_SWAP) {
            return Err(reject(codes::CONTRACT, format!("{} isn't PendleSwap", c.pendleSwap)));
        }
        for s in &c.swaps {
            swap::check_swap_data(&s.swapData, c.pendleSwap, cx.wrapped_native, s.tokenIn, s.tokenOut, None)?;
        }
        a.note("claim interest and rewards".into());
    }
    // Batches.
    else if is!(multicallCall) || is!(callAndReflectCall) {
        if mode != Mode::Direct {
            return Err(reject(codes::UNEXPECTED_FLOW, "a nested batch"));
        }
        let parts: Vec<(Bytes, Mode)> = if is!(multicallCall) {
            let c: R::multicallCall = decode(data)?;
            c.calls.into_iter().map(|c| (c.callData, Mode::InBatch)).collect()
        } else {
            let c: R::callAndReflectCall = decode(data)?;
            if c.reflector != REFLECTOR {
                return Err(reject(codes::CONTRACT, format!("{} isn't Pendle's reflector", c.reflector)));
            }
            let mut v = vec![(c.selfCall1, Mode::SelfCall)];
            if !c.selfCall2.is_empty() {
                v.push((c.selfCall2, Mode::SelfCall));
            }
            v.push((c.reflectCall, Mode::Reflected));
            v
        };
        for (d, m) in parts {
            let fx = check(cx, &d, m)?;
            a.fx.spend.extend(fx.spend);
            a.fx.native_in += fx.native_in;
            a.fx.mins.extend(fx.mins);
            a.fx.notes.extend(fx.notes);
        }
    } else {
        return Err(reject(
            codes::SELECTOR,
            "not a router function Pendle's interface sends (callAndReflect only with Pendle's reflector; swapTokensToTokens, simulate, boostMarkets and requestBurnQuota are refused)",
        ));
    }
    Ok(a.fx)
}

fn claims(a: &Acc<'_, '_>, sys: &[Address], yts: impl Iterator<Item = Address>, markets: &[Address]) -> Verdict {
    for s in sys {
        a.by_sy(*s)?;
    }
    for y in yts {
        a.by_yt(y)?;
    }
    for m in markets {
        a.market(*m)?;
    }
    Ok(())
}
