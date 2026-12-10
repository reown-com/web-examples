# EigenLayer

Policy: `src/apps/eigenlayer/`. Chains: Ethereum (1). EigenLayer's core protocol exists only on
mainnet. Addresses and their sources: `src/apps/eigenlayer/addresses.rs`.

## What is signed

| Flow (app.eigenlayer.xyz) | Request |
|---|---|
| Approve a token for restaking | ERC-20 `approve(StrategyManager, amount)`; bEIGEN `approve(EIGEN, amount)` to wrap |
| Restake an LST or EIGEN | StrategyManager `depositIntoStrategy(strategy, token, amount)` |
| Restake for yourself by signature | StrategyManager `depositIntoStrategyWithSignature(…, staker, …)`; EIP-712 `Deposit` (StrategyManager domain) |
| Delegate to an operator | DelegationManager `delegateTo(operator, approverSignatureAndExpiry, approverSalt)` |
| Change operator | DelegationManager `redelegate(newOperator, …)` |
| Undelegate | DelegationManager `undelegate(you)` |
| Unstake (queue a withdrawal) | DelegationManager `queueWithdrawals(params[])` |
| Complete a withdrawal, as tokens or as shares | DelegationManager `completeQueuedWithdrawal` / `completeQueuedWithdrawals` |
| Create an EigenPod (native restaking) | EigenPodManager `createPod()` |
| Restake validators, checkpoint the pod | your EigenPod's `verifyWithdrawalCredentials`, `startCheckpoint`, `verifyCheckpointProofs` |
| Exit, partially withdraw or consolidate validators (Pectra) | your EigenPod's `requestWithdrawal` / `requestConsolidation` |
| Recover tokens sent to the pod, set a proof submitter | your EigenPod's `recoverTokens`, `setProofSubmitter` |
| Claim rewards | RewardsCoordinator `processClaim` / `processClaims` |
| Set a rewards claimer | RewardsCoordinator `setClaimerFor(claimer)` |
| Wrap or unwrap EIGEN | EIGEN `wrap(amount)` / `unwrap(amount)` |
| Batched approve + deposit (EIP-5792) | `wallet_sendCalls` of the above, simulated in order |

Everything else is refused, including `personal_sign`.

## What the policy guarantees

On top of [the shared guarantees](../GUARANTEES.md#what-every-policy-guarantees):

1. **Only EigenLayer's core contracts and your own pod.** Calls go to the StrategyManager,
   DelegationManager, EigenPodManager, RewardsCoordinator or EIGEN proxies listed in the
   EigenLayer README, or to your EigenPod. The pod's address is computed offline from the
   EigenPodManager's CREATE2 (salt = your address), so a call to anyone else's pod, or to a
   look-alike, is refused. Every selector is decoded with `sol!` bindings; unknown ones are
   refused.
2. **Deposits go into genuine strategies, with the right token.** For the 13 strategies the
   README lists (12 LSTs and EIGEN), the token must be the strategy's `underlyingToken()` (EIGEN
   or bEIGEN for the EIGEN strategy). Any other strategy is signed only if the simulation shows
   the StrategyManager calling `strategy.deposit`, which it does only after its own whitelist
   check (`onlyStrategiesWhitelistedForDeposit`). Whitelisted strategies are EigenLayer's
   `StrategyBase` code, deployed by its `StrategyFactory` or by EigenLayer. You lose at most
   `amount` of the token, and only the strategy may receive it.
3. **Deposits are credited to you.** `depositIntoStrategyWithSignature` and EIP-712 `Deposit`
   signatures must name you as the `staker`. A `Deposit` signature is bound to the
   StrategyManager on mainnet, to a listed strategy and its token, and expires within an hour.
4. **Withdrawals are yours.** `undelegate` must name you. Queued withdrawals can only name you
   (or zero) as the withdrawer, which the contract ignores anyway. Completed withdrawals must
   have you as both `staker` and `withdrawer`, and the contract pays only the withdrawer. Tokens
   requested for a listed strategy must be its own.
5. **Rewards are paid to you.** `processClaim(s)` must have you as `recipient`, and the
   simulation must show you receiving something. `setClaimerFor` may only name you, zero (reset
   to yourself), or an address in `EIGENLAYER_CLAIMERS`.
6. **Pods stay yours.** `recoverTokens` pays only you. The proof submitter may only be you,
   zero, or an address in `EIGENLAYER_PROOF_SUBMITTERS`. Validator exit, withdrawal and
   consolidation requests may spend at most 0.1 ETH in fees (the pod refunds the rest), and only
   the EIP-7002 and EIP-7251 predeploys may receive it.
7. **Operators.** If `EIGENLAYER_OPERATORS` is set, `delegateTo` and `redelegate` may only name
   those operators. Otherwise, any operator the DelegationManager accepts (it reverts unless the
   operator is registered and, where required, its approver signed).
8. **No native value** except the pod request fees above. Approvals go only to the
   StrategyManager (and bEIGEN to EIGEN).

## Cases that can't be guaranteed

1. **Your choice of operator.** Delegating exposes your stake to slashing by every AVS the
   operator allocates it to, and, for redistributable operator sets, to slashed funds being sent
   to the AVS's redistribution recipient. That happens later, by others, and is invisible to the
   simulation. A malicious operator can register with a malicious AVS.
   - Mitigation: `EIGENLAYER_OPERATORS` restricts delegation to vetted operators. Without it,
     only registration is proven.
2. **Strategies the README doesn't list.** Anyone can have the `StrategyFactory` deploy a
   strategy for any ERC-20, including a worthless or malicious token.
   - Mitigation: the simulation proves the StrategyManager accepted the strategy, so the code is
     EigenLayer's; you only deposit a token you already hold. A deposit *signature* for such a
     strategy can't be simulated and is refused.
3. **Token behavior.** Rebasing (stETH rounding), fee-on-transfer, pausable or upgradeable LSTs.
   - Mitigation: the outflow cap is the calldata `amount`; a token that pays a third party fails
     the flow check (fail closed).
4. **Withdrawals complete later.** A queued withdrawal can be completed only after the
   withdrawal delay, and may be reduced by slashing in between. Undelegating and redelegating
   queue all your shares at once.
   - Mitigation: none for slashing. The completion itself is checked when it is signed.
5. **Native restaking proofs.** `startCheckpoint` and `verifyWithdrawalCredentials` read the
   parent beacon block root (EIP-4788) of the block they run in. The anvil simulator doesn't
   reproduce it, so these calls revert in simulation and are refused (fail closed). Proofs
   themselves are verified on-chain; the policy can't judge whether they are fresh.
   - Mitigation: use a simulator that replays EIP-4788 (Tenderly), or submit proofs through
     EigenLayer's proof CLI. `verifyCheckpointProofs` simulates fine.
6. **`EigenPodManager.stake` is refused on purpose.** The pod sets the withdrawal credentials,
   but a 32 ETH beacon deposit for a validator key that already exists only tops up that
   validator, whose credentials may be someone else's. The calldata's key and deposit signature
   can't be tied to you, and the simulation only shows ETH reaching the deposit contract.
   - Mitigation: none; stake validators with the pod as withdrawal credentials outside the app.
7. **Being someone else's claimer or proof submitter.** Rewards claims you make for another
   earner are signed only if they pay you; pod calls on a pod you don't own are refused, even if
   you are its proof submitter.
8. **Operator, AVS and admin flows.** `registerAsOperator`, `modifyOperatorDetails`,
   AllocationManager, PermissionController, AVS rewards submissions and slashing are refused.
   They are operator tooling, not the staker app.
9. **Upgradeable contracts.** Every EigenLayer contract is a proxy (or beacon) EigenLayer can
   upgrade. The policy trusts EigenLayer's contracts as deployed.
10. **Execution differs from simulation.** The strategy's share price, pause flags, the
    operator's registration and the rewards root can change between signing and inclusion.
    - Mitigation: the on-chain checks still hold; the value caps from calldata don't change.
11. **Deployments change.** A new core contract or new chain isn't signed until it's added to
    `addresses.rs`.
