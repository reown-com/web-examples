# Uniswap

Policy: `src/apps/uniswap/`. Chains: Ethereum (1), Optimism (10), Unichain (130), Polygon (137),
Base (8453), Arbitrum (42161). Addresses and their sources: `src/apps/uniswap/addresses.rs`.

## What is signed

| Flow (app.uniswap.org) | Request |
|---|---|
| Swap through v2, v3, v4, or a mixed route, with ETH or tokens, with or without the interface fee | Universal Router `execute(commands, inputs, deadline)` |
| Permit2 allowance for the router (gasless approval) | EIP-712 `PermitSingle` / `PermitBatch` |
| First-time token approval | ERC-20 `approve(Permit2 or the v3 position manager, amount)` |
| UniswapX swap (an off-chain order filled later) | EIP-712 `PermitWitnessTransferFrom` with a `ExclusiveDutchOrder` / `V2DutchOrder` / `V3DutchOrder` / `PriorityOrder` witness |
| Wrap or unwrap ETH | WETH `deposit()` / `withdraw(amount)` |
| v3 liquidity: create, add, remove, collect, close | NonfungiblePositionManager `multicall` of `createAndInitializePoolIfNecessary`, `mint`, `increaseLiquidity`, `decreaseLiquidity`, `collect`, `burn`, `refundETH`, `unwrapWETH9`, `sweepToken` |
| v4 liquidity | PositionManager `multicall` of `initializePool`, `permit` / `permitBatch` (Permit2), `modifyLiquidities` |
| v3 → v4 migration | router `V3_POSITION_MANAGER_PERMIT` / `_CALL`, `V4_POSITION_MANAGER_CALL`, position NFT `Permit` (EIP-712) |
| Revoke Permit2 allowances | Permit2 `lockdown`, `invalidateNonces`, `invalidateUnorderedNonces` |
| Batched approve + swap (EIP-5792) | `wallet_sendCalls` of the above, simulated in order |

Everything else is refused, including `personal_sign`.

## What the policy guarantees

On top of [the shared guarantees](../GUARANTEES.md#what-every-policy-guarantees):

1. **Only Uniswap's routers and position managers.** Every Universal Router version Uniswap
   deployed per chain is allowlisted (v1.2, v2.0, v2.1.1, v2.1.2), each decoded with its own
   input layout. So are the v3 NonfungiblePositionManager, the v4 PositionManager, Permit2 and
   the chain's WETH. Unknown router deployments are refused.
2. **The command stream is decoded in full.** Every Universal Router command is read the way the
   router's `Dispatcher` reads it, including sub-plans (`EXECUTE_SUB_PLAN`, up to 3 deep) and v4
   action plans. An unknown command or v4 action refuses the whole request. `FLAG_ALLOW_REVERT`
   is honoured but changes nothing about the checks.
3. **Swaps pay you.** Every swap, `SWEEP`, `UNWRAP_WETH`, `WRAP_ETH`, v4 `TAKE`, `TAKE_PAIR`
   and `SWEEP` recipient is you (`address(1)`) or the router itself (`address(2)`). A recipient
   that is neither must be a pool on the route. This lets mixed routes pay the next v2 pair
   directly.
4. **Pools are derived, not trusted.** v2 pairs and v3 pools are computed from Uniswap's factory,
   the path's tokens and fees, and the pool init code hash (CREATE2). A look-alike pool deployed
   by someone else has another address and is refused. v4 pools live in the PoolManager.
5. **You pay at most what the calldata says.** The amount you lose per token is capped by
   `amountIn` / `amountInMax`, the Permit2 transfer amounts, v4 `SETTLE` / `SETTLE_ALL`
   amounts, and position `amount0Max` / `amount1Max`. ETH is capped by the call's `value`, and
   the call is refused if no command uses the ETH.
6. **The router keeps nothing.** The router and position managers must end with none of your
   assets, so nothing is left for someone else to sweep.
7. **Fees are capped and go only to Uniswap.** `PAY_PORTION`, `PAY_PORTION_FULL_PRECISION`, v4
   `TAKE_PORTION` and flat-fee `TRANSFER`s may pay only `UNISWAP_FEE_RECIPIENTS`. The fee may be
   at most `UNISWAP_MAX_FEE_BPS` (25 by default) of the output, both in the calldata and in the
   simulated result.
8. **Approvals only to Uniswap.** ERC-20 approvals may go only to Permit2 or the v3 position
   manager. Permit2 allowances, as a transaction or a signature, may go only to a router or the
   v4 position manager, last at most 31 days, and must be used within an hour. Position NFT
   permits and for-all approvals may go only to a router or position manager.
9. **Deadlines.** Router calls must use `execute(…, deadline)`, the variant with a deadline,
   with a deadline at most 3 days ahead (the interface's longest setting). Position manager
   deadlines have the same bound.
10. **Positions are yours.** v3 `mint` and v4 `MINT_POSITION` go to you. `collect` pays you, or
    the position manager on its way to you through `unwrapWETH9` / `sweepToken`, which must pay
    you. Burning a position is the only way a position NFT may leave your account.
11. **UniswapX orders.** The reactor is one listed for the chain, and it is both the permit's
    `spender` and `info.reactor`. The witness type is the one that reactor reads. `swapper` is
    you. The permit's nonce and deadline are the order's. There is no
    `additionalValidationContract`. The input is the permitted token, within the permitted
    amount. Every output goes to you, except fees to Uniswap's recipients within the cap, and at
    least one output goes to you. The deadline is at most an hour away.

## Cases that can't be guaranteed

1. **A bad trade you asked for.** A swap into a worthless or malicious token, at a bad price, or
   with a high slippage setting is a legitimate Uniswap interaction.
   - Mitigation: none beyond the cap on what you pay. `amountOutMin` comes from the frontend.
2. **Token behavior.** Fee-on-transfer, rebasing, blocklisting, pausable or upgradeable tokens,
   and tokens that lie in their events.
   - Mitigation: a fee-on-transfer token's tax recipient gains value, so the request is refused.
     That fails closed: the interface does support such tokens.
3. **v4 hooks.** A hook is arbitrary code that runs inside the swap. It can change prices, take
   a cut through return deltas, or revert.
   - Mitigation: a hook that ends up holding value fails the flow check, unless it is listed in
     `UNISWAP_ALLOWED_HOOKS`. A hook that does harm without holding value isn't detected.
4. **Execution differs from simulation.** Price moves, sandwiches and MEV between signing and
   inclusion.
   - Mitigation: on-chain `amountOutMin` / `amountInMax` and the router deadline.
5. **UniswapX orders are filled later.** The filler, the fill price within the order's decay
   curve, and the cosigner's adjustments (V2 / V3 Dutch and priority orders) are decided after
   signing.
   - Mitigation: the reactor enforces that every output gets at least its decayed minimum. The
     policy checks that the minimums go to you.
6. **Existing positions.** For `increaseLiquidity` on an existing v3 position, the position's
   tokens aren't in the calldata.
   - Mitigation: the pool is recognized after simulation as a genuine Uniswap pool for the
     tokens involved, in any standard fee tier. Each token you pay is capped by the largest
     `amountDesired`, which is a weaker cap than for a mint. A pool in a non-standard fee tier is
     refused (fail closed).
7. **Pool init code hashes.** v2 pairs are recognized with the `@uniswap/v2-sdk` init code hash
   on every chain listed. A chain whose pairs used different bytecode would have its v2 swaps
   refused (fail closed). The fork tests cover Ethereum.
8. **Bridging through the router.** The `ACROSS_V4_DEPOSIT_V3` command is refused. It would need
   the destination chain and recipient decoded and checked like any cross-chain leg (see
   CONTRIBUTING-APP.md).
9. **Smart-wallet batches.** `wallet_sendCalls` is simulated call by call from the account. A
   smart account's own extra logic isn't modeled.
10. **Deployments change.** A new router or reactor isn't signed until it's added to
    `addresses.rs`. Uniswap's own contracts are trusted as deployed.
