# Curve

Policy: `src/apps/curve/`. Chains: Ethereum (1), Optimism (10), Polygon (137), Base (8453),
Arbitrum (42161). The DAO (veCRV, Minter, fee distributors, gauge votes), crvUSD mint markets and
scrvUSD are Ethereum-only. Addresses and their sources: `src/apps/curve/addresses.rs`.

Pools, gauges and LlamaLend markets are permissionless, so they come from Curve's own API, saved
by the operator and loaded at startup (`src/apps/curve/registry.rs`):

```sh
curl -o pools-ethereum.json https://api.curve.finance/v1/getPools/all/ethereum
curl -o lending-ethereum.json https://api.curve.finance/v1/getLendingVaults/all/ethereum
CURVE_API_POOLS=pools-ethereum.json,pools-base.json CURVE_API_LENDING=lending-ethereum.json
```

Without these files only the core contracts are signed: Router NG swaps, pool, gauge and
LlamaLend calls are refused.

## What is signed

| Flow (www.curve.finance) | Request |
|---|---|
| Swap (any route, up to 5 hops, ETH or tokens) | Router NG `exchange(_route, _swap_params, _amount, _expected[, _pools[, _receiver]])` |
| Swap on a pool's page | pool `exchange` / `exchange_underlying` (every generation's overloads, `use_eth`, `receiver`) |
| Deposit | pool `add_liquidity` (fixed or dynamic amounts, `use_eth` / `use_underlying`, `receiver`) |
| Deposit and stake | `DepositAndStakeZap.deposit_and_stake` |
| Withdraw | pool `remove_liquidity`, `remove_liquidity_one_coin`, `remove_liquidity_imbalance` |
| Stake, unstake, claim rewards | gauge `deposit`, `withdraw`, `claim_rewards`, `set_rewards_receiver` |
| Claim CRV | `Minter.mint`, `mint_many` |
| Lock CRV for veCRV | `VotingEscrow.create_lock`, `increase_amount`, `increase_unlock_time`, `withdraw` |
| Claim veCRV fees | `FeeDistributor.claim` / `claim_many` (3CRV and crvUSD distributors) |
| Vote on gauge weights | `GaugeController.vote_for_gauge_weights` |
| crvUSD and LlamaLend loans | controller `create_loan`, `borrow_more`, `add_collateral`, `remove_collateral`, `repay`, self-`liquidate` |
| Lend (LlamaLend), Savings crvUSD | vault `deposit`, `withdraw`, `redeem` |
| First-time approvals | ERC-20 `approve` to one of the contracts above |
| Batched approve + action (EIP-5792) | `wallet_sendCalls` of the above, simulated in order |

Everything else is refused, including typed data and `personal_sign` (curve.finance asks for
neither).

## What the policy guarantees

On top of [the shared guarantees](../GUARANTEES.md#what-every-policy-guarantees):

1. **Only Curve's contracts.** The router and deposit-and-stake zap are the ones curve-js calls
   per chain; the DAO and crvUSD contracts are from Curve's deployment list. Pools, their zaps
   and gauges, and LlamaLend vaults, controllers and LLAMMAs must be in the Curve API snapshot.
   A look-alike pool someone deployed outside Curve's factories isn't listed, and is refused.
2. **Every router hop is decoded.** Each hop's pool is a listed pool (swap types 1-7), a listed
   zap with a listed pool (3), a LLAMMA of a known market, or one of the token contracts the
   router itself wraps or stakes into (8). For `exchange` hops, the route's tokens must be the
   pool's `coins[i]` and `coins[j]`. Synthetix hops (9), unknown swap types and data after the
   last hop are refused.
3. **Everything pays you.** The router's `_receiver`, every pool `receiver`, gauge deposit and
   reward addresses, controller `_for`, the liquidated position and vault `receiver` / `owner`
   must be your account.
4. **You pay at most what the calldata says, in the coins it names.** Router input is capped by
   `_amount` (an ETH swap must send exactly `_amount`). Pool amounts cap the pool's coin at that
   index, as Curve's API lists the coins. LP burns are capped by the burn amount, gauge deposits
   by `_value`, locks by the CRV amount, collateral by `collateral`, repayments by `_d_debt`.
   ETH is allowed only where a coin is ETH or WETH, and only up to that coin's amount.
5. **You get at least the minimum.** The simulated result must give you at least the router's
   `_expected` of the last token, a pool swap's `min_dy`, a single-coin withdrawal's minimum,
   and a deposit's `min_mint_amount` of LP tokens.
6. **Routers and zaps keep nothing.** Router NG and the deposit zaps must end with at most 10
   base units of any of your tokens (rounding of rebasing tokens such as stETH).
7. **Approvals only to Curve.** ERC-20 approvals may go only to the router, the deposit-and-stake
   zap, listed pools and zaps, gauges, controllers and vaults, veCRV and scrvUSD. Permit2 is
   never signed.
8. **Deposit and stake is one pool's.** The LP token, gauge and coins must all belong to one
   listed pool, and `deposit` must be that pool, its zap, or the meta zap for it.
9. **Locks are bounded.** A veCRV unlock time must be in the future and at most 4 years away.

## Cases that can't be guaranteed

1. **A bad trade or deposit you asked for.** A swap at a bad price, high slippage, or a deposit
   into a pool of worthless or malicious tokens is a legitimate Curve interaction: Curve's
   factories are permissionless, and curve.finance lists every pool they create.
   - Mitigation: none beyond the caps and minimums from the calldata.
2. **The pool list is Curve's API at load time.** The policy can't read chain state, so it
   trusts the operator's saved copy of `api.curve.finance`. A pool created after the snapshot is
   refused until the files are refreshed; a pool Curve's API wrongly lists would be trusted.
   - Mitigation: refresh the snapshot regularly; it is fetched from Curve's own API.
3. **Token behavior.** Fee-on-transfer, rebasing, blocklisting or upgradeable tokens, and tokens
   whose events lie. Old Curve gauges (v1) aren't ERC-20 tokens, so staked balances there are
   invisible to the simulation.
   - Mitigation: a fee-on-transfer tax recipient gains value and the request is refused (fails
     closed). The 10-unit dust allowance for routers covers stETH rounding only.
4. **Lending pools with external protocols.** Depositing underlying coins into old lending pools
   (Compound, Aave, Yearn wrappers) sends them to that protocol, which the policy doesn't list:
   the simulation shows a stranger gaining value and the request is refused (fails closed).
   Their legacy deposit zaps are also refused unless reached through deposit-and-stake.
5. **Execution differs from simulation.** Price moves and MEV between signing and inclusion.
   - Mitigation: on-chain `_expected`, `min_dy`, `min_mint_amount` and minimum withdrawals.
6. **Amounts not in the calldata.** `repay` with more than the debt, self-liquidation (pays the
   shortfall of the position) and ERC-4626 `withdraw` (burns however many shares the assets
   cost) don't bound the amount in calldata.
   - Mitigation: each only touches your own position or shares, the controller takes at most
     what is owed, and receivers are you.
7. **Loans can be liquidated.** A crvUSD or LlamaLend loan is liquidated in bands as the
   collateral price falls; that is the product working as designed.
8. **Refused on purpose.** Leverage (`create_loan_extended`, `borrow_more_extended`,
   `repay_extended`, `liquidate_extended`, and the leverage zaps) runs arbitrary 1inch / Odos
   calldata the policy can't verify; `approve(_spender, _allow)` on controllers delegates the
   position; liquidating others, vault `mint`, `exchange_received`, Synthetix router hops,
   L2 CRV minting through the child gauge factory, and `deposit_for` / `mint_for` on someone
   else's behalf are refused.
9. **Smart-wallet batches.** `wallet_sendCalls` is simulated call by call from the account; a
   smart account's own extra logic isn't modeled.
10. **Deployments change.** A new router, zap or DAO contract isn't signed until it's added to
    `addresses.rs`. Curve's contracts are trusted as deployed (crvUSD controllers and the
    DAO-owned contracts can be reconfigured by Curve governance).
