# Aave

Policy: `src/apps/aave/`. Chains: Ethereum (1, Core and Prime markets), Optimism (10), BNB (56),
Polygon (137), Base (8453), Arbitrum (42161), Avalanche (43114). Addresses and their sources:
`src/apps/aave/addresses.rs` (generated from the BGD Labs Aave address book).

## What is signed

| Flow (app.aave.com) | Request |
|---|---|
| Supply, withdraw, borrow, repay | Pool `supply` / `deposit` / `supplyWithPermit`, `withdraw`, `borrow`, `repay` / `repayWithPermit` / `repayWithATokens` |
| Collateral switch, E-mode | Pool `setUserUseReserveAsCollateral`, `setUserEMode` |
| Revoke a position manager | Pool `approvePositionManager(…, false)` |
| ETH in and out | WETH gateway `depositETH`, `withdrawETH` / `withdrawETHWithPermit`, `repayETH`, `borrowETH` |
| Collateral swap, repay with collateral, debt swap, withdraw and swap (ParaSwap) | adapter `swapAndDeposit`, `swapAndRepay`, `swapDebt`, `withdrawAndSwap`; Pool `flashLoanSimple` into the collateral swap or repay adapter |
| Approvals | ERC-20 `approve` to a Pool, gateway, adapter, staking contract or the Umbrella helper; debt token `approveDelegation` to the gateway or the debt swap adapter |
| Gasless approvals | EIP-712 `Permit` (ERC-2612, DAI) and `DelegationWithSig` |
| Safety Module | stkAAVE / stkGHO `stake`, `stakeWithPermit`, `cooldown`, `redeem`, `claimRewards`, `claimRewardsAndStake`, `claimRewardsAndRedeem` |
| Umbrella | stake token `deposit` / `depositWithPermit` / `withdraw` / `redeem` / `cooldown`; batch helper `deposit`, `redeem`, `permit`, `cooldownPermit`, `claimRewardsPermit`, `multicall`; EIP-712 `CooldownWithPermit`, `ClaimAllRewards`, `ClaimSelectedRewards`; rewards controller `claimAllRewards` / `claimSelectedRewards` |
| Savings GHO | sGHO `deposit` / `depositWithPermit` / `withdraw` / `redeem` |
| Liquidity mining rewards | RewardsController `claimAllRewards`, `claimRewards`, `claimAllRewardsToSelf`, `claimRewardsToSelf` |
| Governance delegation | AAVE / aAAVE / stkAAVE `delegate`, `delegateByType` |
| Wrap or unwrap ETH | WETH `deposit()` / `withdraw(amount)` |
| Batched approve + action (EIP-5792) | `wallet_sendCalls` of the above, simulated in order |

Everything else is refused, including `personal_sign`.

## What the policy guarantees

On top of [the shared guarantees](../GUARANTEES.md#what-every-policy-guarantees):

1. **Only Aave's contracts.** Each market's Pool, WETH gateway, ParaSwap adapters and rewards
   controller, the Safety Module, Umbrella and sGHO, as listed in the address book. Token calls
   are approvals (to those contracts only), credit delegation (on a market's own debt tokens)
   and governance delegation (AAVE, aAAVE, stkAAVE).
2. **Known reserves only.** Every asset a call names is one of the market's reserves, so its
   aToken and debt token are known statically. Only the aToken may gain the underlying you
   supply or repay.
3. **Positions are yours.** `onBehalfOf` (supply, borrow, repay, deposit through the gateway)
   and `to` (withdraw) are you. Repaying someone else's debt is refused: the interface never does
   it, and it gives your tokens away.
4. **You pay at most what the calldata says.** The underlying you lose is capped by `amount`
   (or the call's `value` for ETH); the aTokens you lose are capped by the withdrawn, swapped or
   repaid amount (plus a 0.1% flash-loan premium where one applies). `type(uint256).max`, the
   interface's "max", is honoured as "the whole position". Debt tokens may only go down when you
   repay.
5. **Variable rate, referral code 0.** The stable rate was removed in Aave v3.2. Referral codes
   other than `AAVE_REFERRAL_CODES` (default `0`) are refused.
6. **Approvals and delegations only to Aave.** ERC-20 approvals and permits may only go to a
   Pool, gateway, adapter, staking contract or the Umbrella helper. Each of these only moves
   tokens of `msg.sender` (or the flash loan's initiator) in that same call, so an allowance can't
   be used by anyone else. Credit delegation, as a transaction or a signature, only to the gateway
   (`borrowETH`) or the debt swap adapter. Position managers can only be revoked.
7. **Swaps keep their promise.** For ParaSwap adapter calls, third parties (the DEX pools on the
   route) may gain only the token being sold, and you must receive at least
   `minAmountToReceive` of the target (as aTokens for a collateral swap).
8. **Signatures are short-lived and bound.** Permits, delegations and Umbrella signatures must
   name you as owner or user, an Aave contract as spender, delegatee or `caller`, and expire
   within a day. Their domain is pinned to the chain and to a token or contract of the
   deployment.

## Cases that can't be guaranteed

1. **Your own risk choices.** Borrowing close to the liquidation threshold, entering E-mode,
   disabling collateral or supplying a volatile asset are legitimate Aave interactions.
   - Mitigation: none. The Pool enforces health factor checks at execution.
2. **Liquidation later.** A position that is healthy when signed can be liquidated after price
   moves. Liquidation isn't a request you sign.
   - Mitigation: none.
3. **Token behavior.** Fee-on-transfer, rebasing, blocklisting or pausable underlying tokens,
   and upgradeable aTokens.
   - Mitigation: a token tax recipient gaining value is refused (fail closed).
4. **Execution differs from simulation.** Interest accrues and rates change between signing and
   inclusion. A ParaSwap route can be sandwiched within its slippage.
   - Mitigation: the calldata caps; the adapter's on-chain minimum output.
5. **Governance and upgrades.** The Pool, aTokens, gateway and adapters are upgradeable or
   owned by Aave governance. A malicious upgrade isn't detectable from a request.
   - Mitigation: none; Aave's own contracts are trusted as deployed.
6. **Permits are used later.** An ERC-2612 permit or delegation signature can be submitted by
   anyone until its deadline.
   - Mitigation: only for Aave contracts that act for `msg.sender` alone, with a one-day
     deadline.
7. **ParaSwap routes are opaque.** The Augustus calldata isn't decoded; the adapter checks
   Augustus against ParaSwap's registry.
   - Mitigation: the simulation shows what you lose and receive; only the sold token may reach
     third parties.
8. **Governance delegation.** `delegate` moves voting power to any address you choose.
   - Mitigation: none needed for funds: no tokens move.
9. **Refused on purpose.**
   - Swaps and position switches through CoW Protocol (the interface's CoW adapters and
     `GPv2Order` signatures): the order's hooks and flash-loan app data aren't decoded here.
   - Merit / Merkl reward claims, Aave governance voting (`submitVote`) and `metaDelegate`
     signatures.
   - Liquidations, multi-asset `flashLoan`, position-manager actions on your behalf
     (`…OnBehalfOf`), stkABPT and legacy markets (Aave v2, v1).
   - Markets on chains not listed above (Gnosis, Scroll, Linea, Sonic, zkSync, Celo, Metis, …)
     and reserves added after the tables were generated (regenerate them from the address book).
10. **Smart-wallet batches.** `wallet_sendCalls` is simulated call by call from the account. A
    smart account's own extra logic isn't modeled.
