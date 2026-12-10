# Compound III

Policy: `src/apps/compound/`. Chains: Ethereum (1), Optimism (10), Unichain (130), Polygon (137),
Base (8453), Arbitrum (42161). Addresses and their sources: `src/apps/compound/addresses.rs`.

## What is signed

| Flow (app.compound.finance) | Request |
|---|---|
| Lend, repay, add collateral | Comet `supply`, `supplyTo`, `supplyFrom` (from and to you) |
| Withdraw, borrow, remove collateral | Comet `withdraw`, `withdrawTo`, `withdrawFrom` (from and to you) |
| Enable the Bulker (needed for ETH withdrawals and batched actions) | Comet `allow`, `approve`, `allowBySig`; EIP-712 `Authorization` |
| ETH and stETH in and out, batched actions | Bulker `invoke` with `ACTION_SUPPLY_ASSET`, `ACTION_SUPPLY_NATIVE_TOKEN`, `ACTION_WITHDRAW_ASSET`, `ACTION_WITHDRAW_NATIVE_TOKEN`, `ACTION_CLAIM_REWARD`, and on Ethereum `ACTION_SUPPLY_STETH`, `ACTION_WITHDRAW_STETH` |
| Claim COMP | CometRewards `claim`, `claimTo` |
| Approvals | ERC-20 `approve` to a Comet or Bulker; EIP-712 `Permit` to a Comet or Bulker |
| Wrap or unwrap ETH | WETH `deposit()` / `withdraw(amount)` |
| Batched approve + action (EIP-5792) | `wallet_sendCalls` of the above, simulated in order |

Everything else is refused, including `personal_sign`.

## What the policy guarantees

On top of [the shared guarantees](../GUARANTEES.md#what-every-policy-guarantees):

1. **Only Compound's markets.** Every Comet, CometRewards and Bulker is one listed in Compound's
   `roots.json` for the chain. Each Comet accepts only its own base asset and listed collateral
   (the contract reverts otherwise).
2. **Positions are yours.** Every `dst`, `to`, `from` and `src`, in direct Comet calls, in
   every Bulker action and in rewards claims, is you.
3. **You pay at most what the calldata says.** Supplies are capped by `amount` (per asset), ETH
   by the actions' amounts, and the call's `value` must equal them. The Bulker must end with
   nothing of yours.
4. **Only the Bulker manages your position.** `allow`, `approve` on a Comet, `allowBySig` and
   `Authorization` signatures may only grant a chain's Bulker. Revoking always passes.
   Authorization signatures name you as owner and expire within a day.
5. **No transfers.** `transfer`, `transferAsset` and the Bulker's `ACTION_TRANSFER_ASSET` move
   your balance to someone else, and are refused. So are liquidation calls (`absorb`,
   `buyCollateral`).

## Cases that can't be guaranteed

1. **Your own risk choices.** Borrowing near the collateral factor, or supplying volatile
   collateral, is a legitimate Compound interaction.
   - Mitigation: none. Comet checks collateralization at execution.
2. **Liquidation later.** A healthy position can be absorbed after price moves.
   - Mitigation: none.
3. **Bulker allowance is standing.** Allowing the Bulker lets it act for you in any later
   transaction you send to it. The Bulker only acts for `msg.sender`, so nobody else can use it.
   - Mitigation: only the Bulker can be allowed; revoking is always signed.
4. **Token behavior.** stETH transfers round down by 1-2 wei; fee-on-transfer or rebasing
   assets would show up as unexpected flows.
   - Mitigation: unexpected flows are refused (fail closed).
5. **Execution differs from simulation.** Interest accrues between signing and inclusion, so a
   `type(uint256).max` repay or withdraw moves a slightly different amount.
   - Mitigation: none needed: the amount is your own position.
6. **Governance and upgrades.** Comets are upgradeable proxies controlled by Compound
   governance.
   - Mitigation: none; Compound's own contracts are trusted as deployed.
7. **Refused on purpose.** Compound v2 (cTokens), the v2 → v3 migrator, `transfer` /
   `transferAsset`, `ACTION_TRANSFER_ASSET`, governance (`castVote`, `delegate` on COMP), and
   markets on chains not listed above (Linea, Scroll, Mantle, Ronin) or added after this list.
8. **Smart-wallet batches.** `wallet_sendCalls` is simulated call by call from the account. A
   smart account's own extra logic isn't modeled.
