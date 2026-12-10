//! Pendle's ABI, and `TokenInput` / `TokenOutput`: how the router turns any token into SY and back, optionally
//! through an aggregator called by PendleSwap. The nested aggregator calldata is decoded and
//! bound to the tokens, amounts and receiver the outer call declares.

use {
    super::addresses::{KYBERSWAP, ONE_INCH_V6, PENDLE_SWAP, ROUTER, ZEROX_ALLOWANCE_HOLDER},
    crate::policy::{Rejection, Verdict, codes},
    alloy::{
        primitives::{Address, U256, address},
        sol,
        sol_types::{SolCall, SolValue},
    },
};

sol! {
    #[derive(Debug)]
    struct SwapData {
        uint8 swapType;
        address extRouter;
        bytes extCalldata;
        bool needScale;
    }

    #[derive(Debug)]
    struct TokenInput {
        address tokenIn;
        uint256 netTokenIn;
        address tokenMintSy;
        address pendleSwap;
        SwapData swapData;
    }

    #[derive(Debug)]
    struct TokenOutput {
        address tokenOut;
        uint256 minTokenOut;
        address tokenRedeemSy;
        address pendleSwap;
        SwapData swapData;
    }

    #[derive(Debug)]
    struct SwapDataExtra {
        address tokenIn;
        address tokenOut;
        uint256 minOut;
        SwapData swapData;
    }

    #[derive(Debug)]
    struct ApproxParams {
        uint256 guessMin;
        uint256 guessMax;
        uint256 guessOffchain;
        uint256 maxIteration;
        uint256 eps;
    }

    #[derive(Debug)]
    struct Order {
        uint256 salt;
        uint256 expiry;
        uint256 nonce;
        uint8 orderType;
        address token;
        address YT;
        address maker;
        address receiver;
        uint256 makingAmount;
        uint256 lnImpliedRate;
        uint256 failSafeRate;
        bytes permit;
    }

    #[derive(Debug)]
    struct FillOrderParams {
        Order order;
        bytes signature;
        uint256 makingAmount;
    }

    #[derive(Debug, Default)]
    struct LimitOrderData {
        address limitRouter;
        uint256 epsSkipMarket;
        FillOrderParams[] normalFills;
        FillOrderParams[] flashFills;
        bytes optData;
    }

    // KyberSwap MetaAggregationRouterV2.
    #[derive(Debug)]
    struct SwapDescriptionV2 {
        address srcToken;
        address dstToken;
        address[] srcReceivers;
        uint256[] srcAmounts;
        address[] feeReceivers;
        uint256[] feeAmounts;
        address dstReceiver;
        uint256 amount;
        uint256 minReturnAmount;
        uint256 flags;
        bytes permit;
    }

    #[derive(Debug)]
    struct SwapExecutionParams {
        address callTarget;
        address approveTarget;
        bytes targetData;
        SwapDescriptionV2 desc;
        bytes clientData;
    }

    interface IKyber {
        function swap(SwapExecutionParams execution) external payable returns (uint256, uint256);
    }

    // 1inch AggregationRouterV6.
    #[derive(Debug)]
    struct OneInchSwapDescription {
        address srcToken;
        address dstToken;
        address srcReceiver;
        address dstReceiver;
        uint256 amount;
        uint256 minReturnAmount;
        uint256 flags;
    }

    interface IOneInch {
        function swap(address executor, OneInchSwapDescription desc, bytes data) external payable returns (uint256, uint256);
    }

    // 0x: PendleSwap decodes `(tokenOut, quotedAmountIn, quotedMinOut, execCalldata)` and calls
    // AllowanceHolder with `execCalldata`, which calls a Settler.
    #[derive(Debug)]
    struct ZeroExData {
        address tokenOut;
        uint256 quotedAmountIn;
        uint256 quotedMinOut;
        bytes execCalldata;
    }

    #[derive(Debug)]
    struct AllowedSlippage {
        address recipient;
        address buyToken;
        uint256 minAmountOut;
    }

    interface IZeroEx {
        function exec(address operator, address token, uint256 amount, address target, bytes data) external payable returns (bytes);
        function execute(AllowedSlippage slippage, bytes[] actions, bytes32 zid) external payable returns (bool);
    }

    #[derive(Debug)]
    struct Call3 {
        bool allowFailure;
        bytes callData;
    }

    #[derive(Debug)]
    struct RedeemYtIncomeToTokenStruct {
        address yt;
        bool doRedeemInterest;
        bool doRedeemRewards;
        address tokenRedeemSy;
        uint256 minTokenRedeemOut;
    }

    interface IPendleRouter {
        // IPActionSwapPTV3
        function swapExactTokenForPt(address receiver, address market, uint256 minPtOut, ApproxParams guessPtOut, TokenInput input, LimitOrderData limit) external payable;
        function swapExactSyForPt(address receiver, address market, uint256 exactSyIn, uint256 minPtOut, ApproxParams guessPtOut, LimitOrderData limit) external;
        function swapExactPtForToken(address receiver, address market, uint256 exactPtIn, TokenOutput output, LimitOrderData limit) external;
        function swapExactPtForSy(address receiver, address market, uint256 exactPtIn, uint256 minSyOut, LimitOrderData limit) external;
        // IPActionSwapYTV3
        function swapExactTokenForYt(address receiver, address market, uint256 minYtOut, ApproxParams guessYtOut, TokenInput input, LimitOrderData limit) external payable;
        function swapExactSyForYt(address receiver, address market, uint256 exactSyIn, uint256 minYtOut, ApproxParams guessYtOut, LimitOrderData limit) external;
        function swapExactYtForToken(address receiver, address market, uint256 exactYtIn, TokenOutput output, LimitOrderData limit) external;
        function swapExactYtForSy(address receiver, address market, uint256 exactYtIn, uint256 minSyOut, LimitOrderData limit) external;
        // IPActionAddRemoveLiqV3
        function addLiquidityDualTokenAndPt(address receiver, address market, TokenInput input, uint256 netPtDesired, uint256 minLpOut) external payable;
        function addLiquidityDualSyAndPt(address receiver, address market, uint256 netSyDesired, uint256 netPtDesired, uint256 minLpOut) external;
        function addLiquiditySinglePt(address receiver, address market, uint256 netPtIn, uint256 minLpOut, ApproxParams guessPtSwapToSy, LimitOrderData limit) external;
        function addLiquiditySingleToken(address receiver, address market, uint256 minLpOut, ApproxParams guessPtReceivedFromSy, TokenInput input, LimitOrderData limit) external payable;
        function addLiquiditySingleSy(address receiver, address market, uint256 netSyIn, uint256 minLpOut, ApproxParams guessPtReceivedFromSy, LimitOrderData limit) external;
        function addLiquiditySingleTokenKeepYt(address receiver, address market, uint256 minLpOut, uint256 minYtOut, TokenInput input) external payable;
        function addLiquiditySingleSyKeepYt(address receiver, address market, uint256 netSyIn, uint256 minLpOut, uint256 minYtOut) external;
        function removeLiquidityDualTokenAndPt(address receiver, address market, uint256 netLpToRemove, TokenOutput output, uint256 minPtOut) external;
        function removeLiquidityDualSyAndPt(address receiver, address market, uint256 netLpToRemove, uint256 minSyOut, uint256 minPtOut) external;
        function removeLiquiditySinglePt(address receiver, address market, uint256 netLpToRemove, uint256 minPtOut, ApproxParams guessPtReceivedFromSy, LimitOrderData limit) external;
        function removeLiquiditySingleToken(address receiver, address market, uint256 netLpToRemove, TokenOutput output, LimitOrderData limit) external;
        function removeLiquiditySingleSy(address receiver, address market, uint256 netLpToRemove, uint256 minSyOut, LimitOrderData limit) external;
        // IPActionMiscV3
        function mintSyFromToken(address receiver, address SY, uint256 minSyOut, TokenInput input) external payable;
        function redeemSyToToken(address receiver, address SY, uint256 netSyIn, TokenOutput output) external;
        function mintPyFromToken(address receiver, address YT, uint256 minPyOut, TokenInput input) external payable;
        function redeemPyToToken(address receiver, address YT, uint256 netPyIn, TokenOutput output) external;
        function mintPyFromSy(address receiver, address YT, uint256 netSyIn, uint256 minPyOut) external;
        function redeemPyToSy(address receiver, address YT, uint256 netPyIn, uint256 minSyOut) external;
        function redeemDueInterestAndRewards(address user, address[] sys, address[] yts, address[] markets) external;
        function redeemDueInterestAndRewardsV2(address[] SYs, RedeemYtIncomeToTokenStruct[] YTs, address[] markets, address pendleSwap, SwapDataExtra[] swaps) external;
        function swapTokenToTokenViaSy(address receiver, address SY, TokenInput input, address tokenRedeemSy, uint256 minTokenOut) external payable;
        function exitPreExpToToken(address receiver, address market, uint256 netPtIn, uint256 netYtIn, uint256 netLpIn, TokenOutput output, LimitOrderData limit) external;
        function exitPreExpToSy(address receiver, address market, uint256 netPtIn, uint256 netYtIn, uint256 netLpIn, uint256 minSyOut, LimitOrderData limit) external;
        function exitPostExpToToken(address receiver, address market, uint256 netPtIn, uint256 netLpIn, TokenOutput output) external;
        function exitPostExpToSy(address receiver, address market, uint256 netPtIn, uint256 netLpIn, uint256 minSyOut) external;
        function multicall(Call3[] calls) external payable;
        function callAndReflect(address reflector, bytes selfCall1, bytes selfCall2, bytes reflectCall) external payable;
        // IPActionSimple
        function addLiquiditySinglePtSimple(address receiver, address market, uint256 netPtIn, uint256 minLpOut) external;
        function addLiquiditySingleTokenSimple(address receiver, address market, uint256 minLpOut, TokenInput input) external payable;
        function addLiquiditySingleSySimple(address receiver, address market, uint256 netSyIn, uint256 minLpOut) external;
        function removeLiquiditySinglePtSimple(address receiver, address market, uint256 netLpToRemove, uint256 minPtOut) external;
        function swapExactTokenForPtSimple(address receiver, address market, uint256 minPtOut, TokenInput input) external payable;
        function swapExactSyForPtSimple(address receiver, address market, uint256 exactSyIn, uint256 minPtOut) external;
        function swapExactTokenForYtSimple(address receiver, address market, uint256 minYtOut, TokenInput input) external payable;
        function swapExactSyForYtSimple(address receiver, address market, uint256 exactSyIn, uint256 minYtOut) external;
    }

    interface IPLimitRouter {
        function cancelSingle(Order order) external;
        function cancelBatch(Order[] orders) external;
        function increaseNonce() external;
    }
}

pub const NONE: u8 = 0;
pub const KYBER: u8 = 1;
pub const ETH_WETH: u8 = 3;
pub const OKX: u8 = 4;
pub const ONE_INCH: u8 = 5;
pub const PARASWAP: u8 = 6;
pub const ZEROX: u8 = 7;

/// How aggregators spell the native token (Pendle uses the zero address).
const NATIVE_E: Address = address!("EeeeeEeeeEeEeeEeEeEeeEEEeeeeEeeeeeeeEEeE");

pub fn reject(code: &'static str, reason: impl Into<String>) -> Rejection {
    Rejection::new(code, reason)
}

fn bad(why: impl Into<String>) -> Rejection {
    reject("pendle_swap_data", why)
}

fn same_token(pendle: Address, aggregator: Address) -> bool {
    aggregator == pendle || (pendle.is_zero() && aggregator == NATIVE_E)
}

/// Checks a `SwapData` that swaps `src` into `dst` for the router, using at most `max_in` of
/// `src` (when the amount isn't rescaled on-chain).
pub fn check_swap_data(
    s: &SwapData,
    pendle_swap: Address,
    wrapped_native: Address,
    src: Address,
    dst: Address,
    max_in: Option<U256>,
) -> Verdict {
    match s.swapType {
        NONE => {
            if !s.extRouter.is_zero() || !s.extCalldata.is_empty() || src != dst {
                return Err(bad("no aggregator, yet a router, calldata or a different token"));
            }
            Ok(())
        }
        ETH_WETH => {
            let pair = (src.is_zero() && dst == wrapped_native) || (src == wrapped_native && dst.is_zero());
            if !pair || !s.extCalldata.is_empty() || !(s.extRouter.is_zero() || s.extRouter == wrapped_native) {
                return Err(bad("ETH_WETH is only wrapping or unwrapping"));
            }
            Ok(())
        }
        KYBER | ONE_INCH | ZEROX => {
            if pendle_swap != PENDLE_SWAP {
                return Err(reject(codes::CONTRACT, format!("{pendle_swap} isn't PendleSwap")));
            }
            let max_in = if s.needScale { None } else { max_in };
            match s.swapType {
                KYBER => check_kyber(s, src, dst, max_in),
                ONE_INCH => check_one_inch(s, src, dst, max_in),
                _ => check_zerox(s, src, dst, max_in),
            }
        }
        OKX | PARASWAP => Err(reject(
            "pendle_aggregator",
            "OKX and ParaSwap routes are rescaled by helpers on-chain and aren't decoded; ask for a KyberSwap, 1inch or 0x route",
        )),
        t => Err(reject("pendle_aggregator", format!("swap type {t}"))),
    }
}

fn check_kyber(s: &SwapData, src: Address, dst: Address, max_in: Option<U256>) -> Verdict {
    if s.extRouter != KYBERSWAP {
        return Err(reject(codes::CONTRACT, format!("{} isn't KyberSwap's router", s.extRouter)));
    }
    let c = IKyber::swapCall::abi_decode(&s.extCalldata).map_err(|e| bad(format!("KyberSwap calldata: {e}")))?;
    let d = &c.execution.desc;
    if !same_token(src, d.srcToken) || !same_token(dst, d.dstToken) {
        return Err(bad("the KyberSwap route swaps other tokens"));
    }
    if d.dstReceiver != ROUTER {
        return Err(reject(codes::RECIPIENT, format!("the KyberSwap route pays {}, not Pendle's router", d.dstReceiver)));
    }
    if !d.feeReceivers.is_empty() {
        return Err(reject(codes::UNEXPECTED_FLOW, "the KyberSwap route pays a fee"));
    }
    if max_in.is_some_and(|m| d.amount > m) {
        return Err(bad("the KyberSwap route spends more than the input"));
    }
    Ok(())
}

fn check_one_inch(s: &SwapData, src: Address, dst: Address, max_in: Option<U256>) -> Verdict {
    if s.extRouter != ONE_INCH_V6 {
        return Err(reject(codes::CONTRACT, format!("{} isn't 1inch's router", s.extRouter)));
    }
    let c = IOneInch::swapCall::abi_decode(&s.extCalldata)
        .map_err(|_| bad("only 1inch's `swap` returns the output to the router"))?;
    let d = &c.desc;
    if !same_token(src, d.srcToken) || !same_token(dst, d.dstToken) {
        return Err(bad("the 1inch route swaps other tokens"));
    }
    if d.dstReceiver != ROUTER {
        return Err(reject(codes::RECIPIENT, format!("the 1inch route pays {}, not Pendle's router", d.dstReceiver)));
    }
    if max_in.is_some_and(|m| d.amount > m) {
        return Err(bad("the 1inch route spends more than the input"));
    }
    Ok(())
}

fn check_zerox(s: &SwapData, src: Address, dst: Address, max_in: Option<U256>) -> Verdict {
    if s.extRouter != ZEROX_ALLOWANCE_HOLDER {
        return Err(reject(codes::CONTRACT, format!("{} isn't 0x's AllowanceHolder", s.extRouter)));
    }
    let (token_out, quoted_in, quoted_min, exec_data) =
        <(Address, U256, U256, alloy::primitives::Bytes) as SolValue>::abi_decode_params(&s.extCalldata)
            .map_err(|e| bad(format!("0x data: {e}")))?;
    let z = ZeroExData { tokenOut: token_out, quotedAmountIn: quoted_in, quotedMinOut: quoted_min, execCalldata: exec_data };
    if !same_token(dst, z.tokenOut) || z.quotedMinOut.is_zero() {
        return Err(bad("the 0x route has another output token or no minimum"));
    }
    if max_in.is_some_and(|m| z.quotedAmountIn > m) {
        return Err(bad("the 0x route spends more than the input"));
    }
    let exec = IZeroEx::execCall::abi_decode(&z.execCalldata).map_err(|e| bad(format!("AllowanceHolder calldata: {e}")))?;
    if exec.operator != exec.target || !(same_token(src, exec.token) || (src.is_zero() && exec.token.is_zero())) {
        return Err(bad("the 0x route lets another contract spend, or spends another token"));
    }
    let settle = IZeroEx::executeCall::abi_decode(&exec.data).map_err(|e| bad(format!("Settler calldata: {e}")))?;
    let slip = &settle.slippage;
    // PendleSwap forwards the output to the router after checking the quoted minimum.
    if slip.recipient != PENDLE_SWAP {
        return Err(reject(codes::RECIPIENT, format!("the 0x route pays {}, not PendleSwap", slip.recipient)));
    }
    if !same_token(dst, slip.buyToken) {
        return Err(bad("the 0x route buys another token"));
    }
    Ok(())
}

/// The token `TokenInput` takes from the user, and how much.
pub fn check_input(inp: &TokenInput, wrapped_native: Address) -> Verdict {
    if inp.netTokenIn.is_zero() {
        return Err(reject(codes::MALFORMED, "a zero input"));
    }
    if !(inp.pendleSwap.is_zero() || inp.pendleSwap == PENDLE_SWAP) {
        return Err(reject(codes::CONTRACT, format!("{} isn't PendleSwap", inp.pendleSwap)));
    }
    check_swap_data(&inp.swapData, inp.pendleSwap, wrapped_native, inp.tokenIn, inp.tokenMintSy, Some(inp.netTokenIn))
}

pub fn check_output(out: &TokenOutput, wrapped_native: Address) -> Verdict {
    if out.minTokenOut.is_zero() {
        return Err(reject("pendle_no_minimum", "a swap with no minimum output can return nothing"));
    }
    if !(out.pendleSwap.is_zero() || out.pendleSwap == PENDLE_SWAP) {
        return Err(reject(codes::CONTRACT, format!("{} isn't PendleSwap", out.pendleSwap)));
    }
    check_swap_data(&out.swapData, out.pendleSwap, wrapped_native, out.tokenRedeemSy, out.tokenOut, None)
}

/// Orders filled alongside the AMM: their maker is someone else, who signed them; they must be
/// for the market's YT and go through Pendle's limit router.
pub fn check_limit(l: &LimitOrderData, yt: Address) -> Verdict {
    if l.limitRouter.is_zero() {
        if !l.normalFills.is_empty() || !l.flashFills.is_empty() {
            return Err(reject(codes::MALFORMED, "fills without a limit router"));
        }
        return Ok(());
    }
    if l.limitRouter != super::addresses::LIMIT_ROUTER {
        return Err(reject(codes::CONTRACT, format!("{} isn't Pendle's limit router", l.limitRouter)));
    }
    if l.normalFills.iter().chain(&l.flashFills).any(|f| f.order.YT != yt) {
        return Err(reject(codes::UNEXPECTED_FLOW, "a limit order for another market"));
    }
    Ok(())
}

/// The policy's view of an asset: Pendle uses the zero address for the native token.
pub fn asset(token: Address) -> crate::simulate::Asset {
    if token.is_zero() {
        crate::simulate::Asset::Native
    } else {
        crate::simulate::Asset::Erc20 { token }
    }
}
