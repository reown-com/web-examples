# Spark

Policy: `src/apps/spark/`. Chains: Ethereum (1); sUSDC and PSM3 on Optimism (10), Unichain
(130), Base (8453) and Arbitrum (42161). Addresses and their sources:
`src/apps/spark/addresses.rs` (Spark's address registry).

SparkLend is an Aave v3 fork: its Pool and WETH gateway calls are checked by the Aave policy's
code (`src/apps/aave/pool.rs`) with SparkLend's reserves. Savings, farm and PSM3 calls are
checked by the Sky policy's code (`src/apps/sky/savings.rs`).

## What is signed

| Flow (app.spark.fi) | Request |
|---|---|
| Borrow: supply, withdraw, borrow, repay, collateral, E-mode | SparkLend Pool `supply` / `deposit` / `supplyWithPermit`, `withdraw`, `borrow`, `repay` / `repayWithPermit` / `repayWithATokens`, `setUserUseReserveAsCollateral`, `setUserEMode` |
| ETH in and out | SparkLend WETH gateway `depositETH`, `withdrawETH`, `repayETH`, `borrowETH` |
| Savings | sDAI, sUSDS, sUSDC, spUSDC, spUSDT, spETH, spPYUSD `deposit` / `mint` / `withdraw` / `redeem` (with referral or slippage overloads), sUSDC `exit` |
| USDC ↔ sUSDS in one step | PSM actions `swapAndDeposit`, `withdrawAndSwap`, `redeemAndSwap` |
| SPK farm, SPK staking | USDS → SPK farm `stake` / `withdraw` / `getReward` / `exit`; stSPK `deposit`, `withdraw`, `redeem`, `claim`, `claimBatch` |
| Rewards | Spark rewards `claim` |
| Layer 2 savings | sUSDC (UsdcVaultL2) calls; PSM3 `swapExactIn` / `swapExactOut` between USDC, USDS, sUSDS |
| Approvals and delegation | ERC-20 `approve`, EIP-712 `Permit` to the contracts above; debt token `approveDelegation` / `DelegationWithSig` to the gateway |
| Batched approve + action (EIP-5792) | `wallet_sendCalls` of the above, simulated in order |

Everything else is refused, including `personal_sign`.

## What the policy guarantees

On top of [the shared guarantees](../GUARANTEES.md#what-every-policy-guarantees):

1. **Only Spark's contracts.** Every call goes to a contract in Spark's registry or is an
   approval, permit or credit delegation to one of them.
2. **Known reserves only.** SparkLend assets are listed reserves; only their spToken may gain
   what you supply or repay. Variable rate only; referral codes `0` or `128` (configurable with
   `SPARK_REFERRAL_CODES`).
3. **Everything is yours.** `onBehalfOf`, `to`, `receiver`, `owner`, `claimer`, `recipient` and
   rewards `account` are you.
4. **You pay at most what the calldata says.** Supplies, repays, deposits, stakes and swaps are
   capped by their amounts (or the call's ETH value); the PSM actions contract must end with
   nothing.
5. **Signatures are short-lived and bound.** Permits and delegations name you as owner, a Spark
   contract as spender or delegatee, and expire within a day.

## Cases that can't be guaranteed

1. **Your own risk choices.** Borrowing near the liquidation threshold, E-mode, disabling
   collateral, staking SPK (slashable through Symbiotic) are legitimate Spark interactions.
   - Mitigation: none; the contracts enforce health factors and terms.
2. **Liquidation later.** A healthy SparkLend position can be liquidated after price moves.
   - Mitigation: none.
3. **Share-based amounts.** `mint`, `withdraw` and stSPK `withdraw` move amounts that follow the
   share price.
   - Mitigation: only the vault can take them; nobody else may gain.
4. **Referral codes.** In SparkLend and Spark savings, referral codes only tag events.
5. **Governance and upgrades.** SparkLend, the vaults and PSMs are upgradeable by Spark and Sky
   governance.
   - Mitigation: none; the deployed contracts are trusted.
6. **Refused on purpose.** SparkLend on Gnosis, SparkLend incentives claims, savings intents
   (`SPARK_SAVINGS_INTENTS`), Morpho vaults curated by Spark (sign them through the Morpho
   policy), liquidations, flash loans and position managers, bridging, and contracts added to
   the registry after these tables.
7. **Smart-wallet batches.** `wallet_sendCalls` is simulated call by call from the account. A
   smart account's own extra logic isn't modeled.
