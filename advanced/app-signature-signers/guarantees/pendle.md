# Pendle

Policy: `src/apps/pendle/`. Chains: Ethereum (1), BNB (56), Base (8453), Arbitrum (42161).
Addresses and their sources: `src/apps/pendle/addresses.rs`; markets: `src/apps/pendle/markets.rs`
(713 markets, active and expired, from Pendle's API).

## What is signed

| Flow (app.pendle.finance) | Request |
|---|---|
| Buy / sell PT or YT with any token or SY | Router `swapExactTokenForPt/Yt`, `swapExactSyForPt/Yt`, `swapExactPt/YtForToken`, `swapExactPt/YtForSy`, and the `*Simple` variants |
| Add / remove liquidity (single token, SY, PT, dual, zap keeping YT) | Router `addLiquidity*`, `removeLiquidity*` |
| Mint / redeem SY, PT+YT | Router `mintSyFromToken`, `redeemSyToToken`, `mintPyFromToken/Sy`, `redeemPyToToken/Sy` |
| Exit a position before or after expiry | Router `exitPreExpToToken/Sy`, `exitPostExpToToken/Sy` |
| Swap any token through an SY | Router `swapTokenToTokenViaSy` |
| Claim interest and rewards | Router `redeemDueInterestAndRewards`, `redeemDueInterestAndRewardsV2` |
| Several of the above at once; roll over to another market | Router `multicall`; `callAndReflect` with Pendle's reflector |
| Limit order | EIP-712 `Order` on the limit router; limit router `cancelSingle`, `cancelBatch`, `increaseNonce` |
| First-time approval | ERC-20 `approve` to the router or the limit router |

Everything else is refused, including `personal_sign`, `swapTokensToTokens`, `simulate`,
`boostMarkets`, `requestBurnQuota`, `preSign*` and Permit2.

## What the policy guarantees

On top of [the shared guarantees](../GUARANTEES.md#what-every-policy-guarantees):

1. **Only Pendle's router and limit router,** and only listed markets: every `market`, `SY` and
   `YT` argument (and every SY, YT and market a claim names) is in the market list. The router
   trusts the `market` it's given, so this is what stops a fake market from taking your tokens.
2. **You receive.** Every `receiver` is you. In `callAndReflect`, the first calls may pay Pendle's
   reflector, which must end up holding nothing; the reflected call must pay you.
3. **Bounded in and out.** You lose at most what each call declares (`netTokenIn`, `exactPtIn`,
   `netLpToRemove`, …; PT and YT both for `redeemPy*`), with native value exactly the native
   input; after simulation you receive at least every non-zero minimum the call declares
   (`minPtOut`, `minTokenOut`, `minLpOut`, …), and a call whose minimums are all zero is refused.
4. **Nested aggregator calls are decoded and bound** (`TokenInput` / `TokenOutput` / claims'
   `SwapDataExtra`):
   - no aggregator: no router or calldata, and the token minted into SY is the token in;
   - ETH/WETH: only wrapping or unwrapping;
   - PendleSwap must be Pendle's own;
   - KyberSwap (MetaAggregationRouterV2): source and destination tokens match the outer call,
     the output is paid to Pendle's router, no fee receivers, the amount is at most the input;
   - 1inch (AggregationRouterV6 `swap`): the same;
   - 0x (AllowanceHolder → Settler): output token and minimum match, the spender is the Settler
     it calls, the token is the input, and the Settler pays PendleSwap (which checks the quoted
     minimum and forwards to the router);
   - OKX and ParaSwap: refused.
5. **Limit-order fills** go through Pendle's limit router and are for the market's own YT.
6. **Limit orders you sign:** Pendle's domain (`Pendle Limit Order Protocol`, `1`, the limit
   router, this chain) and exact `Order` type; maker and receiver are you; the YT is listed; no
   token permit inside; expiry in the future and at most `PENDLE_MAX_ORDER_DAYS` (180) away.
7. **Who gains after simulation:** only addresses that traded with the route (ran code, or gave up
   an asset in exchange: markets, SY contracts, aggregator pools, RFQ makers, limit-order makers),
   Pendle's treasury and PendleSwap's refund receiver. The router, PendleSwap, the reflector, the
   limit router and the aggregators' routers keep nothing.

## Cases that can't be guaranteed

1. **Price.** The policy can't price PT, YT, LP or SY against the token you pay or receive. The
   floor is the minimum in the calldata, which the interface derives from its quote and your
   slippage setting. A request with a deliberately low (but non-zero) minimum is signed.
   - Mitigation: the minimums are enforced by the router on-chain and checked after simulation;
     the router's own guess parameters can't move value.
2. **New markets.** Markets are a snapshot of Pendle's list; a market listed later is refused
   until the list is regenerated or it's added with `PENDLE_EXTRA_MARKETS`. A policy can't read
   chain state, so it can't ask Pendle's market factory whether a market is genuine (shared-code
   gap: no on-chain reads during `inspect`).
3. **Which tokens an SY accepts.** `tokenMintSy` / `tokenRedeemSy` aren't listed per SY; a token
   the SY doesn't accept makes the simulation revert.
4. **Aggregator internals.** The aggregators' executors and pools are chosen by their routes and
   aren't named in a way the policy can check. A route that pays part of the output to an
   address outside the swap (for example KyberSwap collecting positive slippage) is refused,
   which also refuses some real interface routes (fail closed).
5. **Limit order prices.** An order's `lnImpliedRate` sets its price; the policy can't compare it
   with the market. `token` (what the order pays or receives) isn't checked against the SY's
   accepted tokens.
6. **State drift.** Between simulation and inclusion: price moves (bounded by the minimums),
   expiry passing, limit orders filled or cancelled by others.
7. **Upgradeable contracts.** The router's facets, PendleSwap and SY contracts are upgradeable by
   Pendle's governance; the policy trusts the deployed implementation.
8. **Refused on purpose:** OKX and ParaSwap routes; `swapTokensToTokens` (a bare aggregator swap
   with no Pendle market); `callAndReflect` with any reflector but Pendle's; nested batches;
   outputs to anyone but you; limit orders carrying a permit; Permit2 and EIP-2612 signatures
   (the interface uses approvals).
