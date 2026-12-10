# Rocket Pool

Policy: `src/apps/rocketpool/`. Chains: Ethereum (1). Addresses and their sources:
`src/apps/rocketpool/addresses.rs`.

## What is signed

| Flow (stake.rocketpool.net) | Request |
|---|---|
| Stake ETH at the protocol rate | RocketDepositPool `deposit()` with ETH |
| Stake ETH through the best route (deposit pool, Uniswap v3 and Balancer rETH/WETH pools) | RocketSwapRouter `swapTo(uniswapPortion, balancerPortion, minTokensOut, idealTokensOut)` with ETH |
| Unstake rETH through the best route (pools and/or a burn) | RocketSwapRouter `swapFrom(uniswapPortion, balancerPortion, minTokensOut, idealTokensOut, tokensIn)` |
| Unstake rETH at the protocol rate, while the network holds collateral | rETH `burn(amount)` |
| First-time rETH approval for unstaking | rETH `approve` / `increaseAllowance` to RocketSwapRouter |
| Approve then unstake in one step (EIP-5792) | `wallet_sendCalls` of the above, simulated in order |

Everything else is refused: typed data, `personal_sign`, rETH transfers, RPL, and every
node-operator contract.

## What the policy guarantees

On top of [the shared guarantees](../GUARANTEES.md#what-every-policy-guarantees):

1. **Only the current Rocket Pool contracts.** The deposit pool, rETH and the swap router are
   the ones RocketStorage and docs.rocketpool.net list today (the deposit pool is v1.4, Saturn
   1). Deposit pools from earlier versions are refused.
2. **You pay at most what the call says.** ETH is capped by the call's `value`; rETH by `burn`'s
   amount or `swapFrom`'s `tokensIn`. Every other asset of yours must not decrease.
3. **You get the staking token back.** A deposit must give you rETH, a burn must give you ETH,
   `swapTo` must give you at least `minTokensOut` rETH, and `swapFrom` at least `minTokensOut`
   ETH, in the simulation (summed over a batch).
4. **Swaps have slippage protection.** `minTokensOut` of zero is refused
   (`rocketpool_no_min_out`), as is a split with no Uniswap and no Balancer portion.
5. **Value goes only into Rocket Pool and the router's pools.** Only the deposit pool, the vault,
   rETH, WETH, the Uniswap v3 rETH/WETH 0.05% pool and the Balancer vault may gain value. The
   swap router and the Uniswap SwapRouter must end with none of your funds. ETH the deposit
   pool or the vault itself sends on during the call (a deposit assigned to a waiting
   validator) is allowed; see case 4 below.
6. **The only approval is rETH to the swap router.** Approvals of rETH to anyone else, and
   for-all approvals, are refused; revocations are allowed.
7. **No value on calls that take none.** `burn`, `swapFrom` and approvals must send no ETH;
   `deposit()` must carry no arguments and a non-zero value.

## Cases that can't be guaranteed

1. **The protocol rate, fee and limits.** The deposit fee (0.05% today), minimum deposit,
   deposit pool capacity and the rETH exchange rate are set on-chain by the protocol DAO and
   the oracle DAO.
   - Mitigation: the simulation applies them as they are now; a deposit must yield some rETH.
     The policy doesn't judge the rate itself.
2. **A bad price you accepted.** `swapTo` / `swapFrom` route through public pools; the
   frontend picks the split and `minTokensOut` from its own quote.
   - Mitigation: a zero minimum is refused, and the simulated output must meet the minimum.
     A low but non-zero minimum (high slippage) is the user's choice and is signed.
3. **State drift between simulation and inclusion.** Collateral available for a burn, deposit
   pool capacity and pool prices change block by block. A burn that simulated fine can revert
   when the collateral is gone, and `swapTo`'s split between the deposit pool and the exchanges
   depends on the capacity at execution.
   - Mitigation: on-chain checks revert rather than pay less (`burn` requires collateral, the
     router enforces `minTokensOut`). Nothing is lost but gas.
4. **Deposit assignment to validators.** A deposit can be assigned at once to node operators'
   minipool / megapool contracts waiting in the queue. Those addresses come from the protocol's
   queue, not from the request, and aren't known before simulation.
   - Mitigation: only ETH sent by the deposit pool or the vault themselves is allowed to such
     addresses. ETH reaching any other address still fails the flow check. The policy can't
     prove an address is a genuine minipool without an on-chain read (`minipool.exists` /
     megapool registry in RocketStorage).
5. **Upgrades.** Rocket Pool replaces network contracts through DAO upgrades (Atlas, Houston,
   Saturn each deployed a new deposit pool). rETH and RocketStorage are not upgradeable
   proxies, but the contracts RocketStorage points to change. Upgraded logic is trusted as
   deployed.
   - Mitigation: addresses are pinned. After an upgrade, a new deposit pool is refused (fail
     closed) until `addresses.rs` is refreshed from RocketStorage. The swap router resolves the
     deposit pool from RocketStorage at run time, so a `swapTo` keeps working across upgrades;
     the simulation still checks what it does.
6. **Node operators.** Node registration, withdrawal addresses, RPL staking, bond deposits,
   megapool management and rewards claims (`RocketNodeManager`, `RocketNodeDeposit`,
   `RocketNodeStaking`, `RocketMerkleDistributorMainnet`, megapools) are refused on purpose.
   They are done with the Smartnode CLI, not this frontend, and `setWithdrawalAddress` /
   `setRPLWithdrawalAddress` can hand a node's funds to anyone.
   - Mitigation: none; a node-operator frontend needs its own policy (withdrawal addresses must
     be the user, RPL approvals only to RocketNodeStaking, claims paid to the node's own
     withdrawal address).
7. **rETH on L2s and other routes.** rETH bridged to L2s (Arbitrum, Optimism, Base, …) and
   swaps through other DEX frontends aren't Rocket Pool's staking frontend and are refused.
   - Mitigation: none.
8. **Smart-wallet batches.** `wallet_sendCalls` is simulated call by call from the account. A
   smart account's own extra logic isn't modeled.
