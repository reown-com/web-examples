# 1inch

Policy: `src/apps/oneinch/`. Chains: Ethereum (1), Optimism (10), BNB Chain (56), Unichain (130),
Polygon (137), Base (8453), Arbitrum (42161), Avalanche (43114). Addresses and their sources:
`src/apps/oneinch/addresses.rs`.

## What is signed

| Flow (app.1inch.io) | Request |
|---|---|
| Classic ("legacy mode") swap through the aggregator | Aggregation Router v6 `swap(executor, desc, data)` |
| Classic swap on a single route of Uniswap v2/v3-style or Curve pools | `unoswap`, `unoswap2`, `unoswap3`, `unoswapTo*`, `ethUnoswap*`, `ethUnoswapTo*` |
| Classic swap filled by Clipper | `clipperSwap`, `clipperSwapTo` |
| Classic swap with a gasless approval | `permitAndCall(permit, <one of the swaps above>)` |
| Fusion swap (an intent filled later by a resolver) | EIP-712 `Order` (Limit Order Protocol v4, domain "1inch Aggregation Router" v6) with an extension |
| Fusion swap selling ETH | `NativeOrderFactory.create(order)` |
| Fusion+ cross-chain swap | EIP-712 `Order` whose taker asset is the cross-chain placeholder |
| Limit order | EIP-712 `Order` without an extension |
| Cancel an order, all orders of a series | `cancelOrder`, `cancelOrders`, `bitsInvalidateForOrder`, `increaseEpoch`, `advanceEpoch` |
| First-time token approval | ERC-20 `approve` / `increaseAllowance` (router or Permit2) |
| Gasless approval | EIP-2612 / DAI `Permit` for the router, Permit2 `PermitSingle` / `PermitBatch` for the router, Permit2 `approve` |
| Wrap or unwrap ETH | WETH `deposit()` / `withdraw(amount)` |
| Batched approve + swap (EIP-5792) | `wallet_sendCalls` of the above, simulated in order |

Everything else is refused, including `personal_sign`.

## What the policy guarantees

On top of [the shared guarantees](../GUARANTEES.md#what-every-policy-guarantees):

1. **Only 1inch's router and factory.** Transactions go to the Aggregation Router v6 (which is
   also the Limit Order Protocol v4), the `NativeOrderFactory`, the chain's WETH, or a token
   (approvals only). Unknown router functions refuse the request, including taking someone
   else's order (`fillOrder*`, `fillContractOrder*`).
2. **Swaps pay you.** `dstReceiver` (generic swap), `to` (`unoswapTo*`, `ethUnoswapTo*`) and
   `recipient` (`clipperSwapTo`) must be you. The other variants pay `msg.sender` by
   construction.
3. **You pay at most what the calldata says.** The amount you lose is capped by `desc.amount`,
   `amount` or `inputAmount`; ETH is capped by the call's value, which must equal the ETH
   amount the swap declares.
4. **You receive at least the minimum.** The simulation must show you gaining at least
   `minReturnAmount` of `dstToken` (generic swap), `outputAmount` of `dstToken` (Clipper), or
   `minReturn` of the swap's output (unoswap, whose output token is the last pool's).
5. **Nobody else keeps your funds.** Every address that gains value must be a venue that also
   pays something out (a pool, a market maker), the chain's WETH, or a configured fee recipient
   within its cap. Pools named in `unoswap` calldata must pay out, so a "pool" that only takes
   the input is refused. The router and the executor may keep at most 0.1% of what moved
   through them (1inch's executors keep leftovers on purpose).
6. **Fees are capped and configured.** A classic swap may pay only `ONEINCH_FEE_RECIPIENTS`,
   at most `ONEINCH_MAX_FEE_BPS` of what you pay (fees taken from the input) or receive. Real
   integrator fees to unconfigured addresses are refused (see the fork tests).
7. **Permits only for the router.** A permit inside `permitAndCall` must be yours and for the
   router, with a deadline at most 7 days ahead. Signed permits follow the same rules; Permit2
   allowances may go only to the router, last at most 31 days and be used within a day.
   Approvals may go only to the router or Permit2.
8. **Orders.** The domain is the router on the request's chain, with the exact v4 `Order` type.
   The maker is you. The receiver is you (or zero, which means you). An order expires: within a
   year for a limit order, within a day for a Fusion or Fusion+ order. No pre-interaction is
   allowed. A cross-chain order must carry its escrow extension, and its receiver on the
   destination chain must be your address.
9. **Native orders.** `NativeOrderFactory.create` sends exactly `makingAmount`, for an order
   selling the wrapped native token, with the order rules above. The clone the factory creates
   may hold the wrapped ETH.
10. **Order cancellation is always yours.** The cancel functions only ever touch the sender's
    own orders, and must send no value.

## Cases that can't be guaranteed

1. **A bad trade you asked for.** Swapping into a worthless token, at a bad price, or with a
   high slippage setting is a legitimate 1inch interaction.
   - Mitigation: none beyond the minimum return and the input cap, both from the frontend.
2. **The executor's route.** The generic `swap` hands your tokens to an executor whose route is
   opaque calldata. 1inch doesn't publish its executor addresses, so by default any executor is
   accepted, and only the simulation checks (you receive the minimum, venues only, dust only)
   apply. An executor built to look like a venue (taking your tokens and paying out a little of
   something else) passes those checks.
   - Mitigation: set `ONEINCH_EXECUTORS` to 1inch's executors (seen in its API responses) to
     refuse any other.
3. **Pools in `unoswap` aren't proven genuine.** Uniswap v3 hops are checked by the router itself
   (it derives the pool from Uniswap's factory in the swap callback). Uniswap v2-style and
   Curve hops can name any contract.
   - Mitigation: each named pool must pay something out in the simulation; you must receive at
     least `minReturn`.
4. **No deadline on classic swaps.** Router v6 swaps carry no deadline: a transaction that stays
   pending can execute later, at a worse price.
   - Mitigation: `minReturn` still holds on-chain.
5. **Fusion and Fusion+ terms live in the extension.** A Fusion order is bound to its extension
   only by the low 160 bits of `salt`, and the wallet signs the order struct alone. The
   extension sets the auction (the price curve the resolver fills at), the resolver whitelist,
   fees and, for Fusion+, the destination chain, the destination token and the escrow
   timelocks. The policy can't read any of it, so the price of a Fusion order isn't guaranteed:
   an extension with a hostile taking-amount getter could let it be filled for almost nothing.
   - Mitigation: what you give is capped (`makingAmount` of `makerAsset`, by you, expiring
     within a day); the receiver is you; pre-interactions are refused. Set
     `ONEINCH_SIGN_EXTENSION_ORDERS=false` to sign plain limit orders only, whose terms are all
     in the signature.
6. **Fusion orders with fees hide their receiver.** When a Fusion order carries fees, its
   `receiver` is 1inch's settlement (or fee) extension, which forwards to the real receiver
   written in the extension.
   - Mitigation: refused by default; `ONEINCH_ALLOW_HIDDEN_RECEIVER=true` signs them, accepting
     that the receiver isn't checked.
7. **Fusion+ destinations.** The destination chain and token are in the extension; non-EVM
   destinations encode the receiver partly in the extension too.
   - Mitigation: the order's `receiver` (the destination receiver's low 20 bytes) must be your
     address, so non-EVM destinations are refused.
8. **Orders are filled later.** Who fills, when, and at which point of the auction is decided
   after signing.
   - Mitigation: the protocol enforces the order's amounts and expiry.
9. **Token behavior.** Fee-on-transfer, rebasing, blocklisting, pausable or upgradeable tokens.
   - Mitigation: a token tax recipient gains value without paying out, so the request is
     refused (fail closed).
10. **Execution differs from simulation.** Price moves and MEV between signing and inclusion.
    - Mitigation: `minReturn` on-chain.
11. **Flows refused on purpose.** Taking orders (`fillOrder*`), cancelling a native order through
    its clone, orders with pre-interactions, Permit2 transfer signatures, and swaps paying
    anyone but you (including 1inch's "custom recipient" setting).
12. **Smart-wallet batches.** `wallet_sendCalls` is simulated call by call from the account. A
    smart account's own extra logic isn't modeled.
13. **Deployments change.** A new router version, settlement or factory isn't signed until it's
    added to `addresses.rs`. The router is not upgradeable; 1inch can pause it.
