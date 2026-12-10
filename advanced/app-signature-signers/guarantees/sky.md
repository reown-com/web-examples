# Sky

Policy: `src/apps/sky/`. Chains: Ethereum (1); PSM3 swaps on Optimism (10), Unichain (130),
Base (8453) and Arbitrum (42161). Addresses and their sources: `src/apps/sky/addresses.rs`
(Sky's chainlog; Spark's address registry for layer 2 PSM3).

## What is signed

| Flow (app.sky.money) | Request |
|---|---|
| Upgrade DAI → USDS (and back), MKR → SKY | `DaiUsds.daiToUsds` / `usdsToDai`, `MkrSky.mkrToSky` |
| Trade USDC ↔ USDS | USDC Lite PSM wrapper `sellGem` / `buyGem` |
| Savings (sUSDS), Expert stUSDS | `deposit` / `mint` (with or without referral), `withdraw`, `redeem` |
| Rewards (USDS → SKY, SPK, Chronicle points, GROVE) | farm `stake` (with or without referral), `withdraw`, `getReward`, `exit` |
| Staking Engine (stake SKY, borrow USDS, delegate, farm) | `LockstakeEngine` `open`, `lock`, `free`, `freeNoFee`, `draw`, `wipe`, `wipeAll`, `selectFarm`, `selectVoteDelegate`, `getReward`, `nope`, `multicall` of these |
| Savings and trade on layer 2s | PSM3 `swapExactIn` / `swapExactOut` between USDC, USDS and sUSDS |
| Approvals | ERC-20 `approve` and EIP-712 `Permit` to the contracts above |
| Batched approve + action (EIP-5792) | `wallet_sendCalls` of the above, simulated in order |

Everything else is refused, including `personal_sign`.

## What the policy guarantees

On top of [the shared guarantees](../GUARANTEES.md#what-every-policy-guarantees):

1. **Only Sky's contracts.** Every call goes to a contract in Sky's chainlog (or Spark's PSM3 on
   a layer 2), or is an approval or permit to one of them.
2. **Everything is yours.** Every `usr`, `receiver`, `owner`, `to` and Staking Engine `owner`
   is you, including inside an engine `multicall`.
3. **You pay at most what the calldata says.** Conversions, deposits, stakes, locks and
   repayments are capped by their amounts; a PSM `buyGem` by the USDC bought, in USDS, plus
   0.1% for the PSM fee; a PSM3 swap by `amountIn` / `maxAmountIn`.
4. **Nobody else gains.** Only the contract you deposit into, stake in or trade with may gain
   (and, for the Staking Engine, the Chief, where vote delegates lock delegated SKY).
   lsSKY, the engine's internal receipt minted to your position's urn or farm, is the only
   third-party gain set aside.
5. **Your Staking Engine position stays yours.** `hope` (letting another address manage it) is
   refused; farms must be the engine's own.

## Cases that can't be guaranteed

1. **Your own risk choices.** Borrowing USDS against staked SKY can be liquidated; freeing staked
   SKY pays the exit fee; stUSDS can be used to absorb losses.
   - Mitigation: none; these are the protocol's terms.
2. **Vote delegates.** `selectVoteDelegate` moves your voting power to any delegate contract the
   engine accepts.
   - Mitigation: none needed for funds: no tokens move to the delegate.
3. **Referral codes.** Any referral code is accepted: in Sky's contracts it is only an event tag.
4. **Share-based amounts.** `mint`, `withdraw` and `wipeAll` move amounts that follow the share
   price or debt, not a calldata cap.
   - Mitigation: only the vault or engine can take them; nobody else may gain.
5. **Governance.** Sky's contracts are governed by Sky governance (fees, rates, upgrades).
   - Mitigation: none; the deployed contracts are trusted.
6. **Refused on purpose.** Trade through CoW Protocol (the interface's swap widget), the Sky
   Token Rewards and SKY → SPK claims outside the farms above, legacy Maker vaults and DSProxy
   (no longer in the interface), Seal Engine (`LOCKSTAKE_ENGINE_OLD_V1`) and migration, PSM3
   liquidity `deposit` / `withdraw`, and bridging.
7. **Smart-wallet batches.** `wallet_sendCalls` is simulated call by call from the account. A
   smart account's own extra logic isn't modeled.
