# Lido

Policy: `src/apps/lido/`. Chains: Ethereum (1), Optimism (10), Unichain (130), Base (8453),
Arbitrum (42161), Linea (59144). Addresses and their sources: `src/apps/lido/addresses.rs`.

## What is signed

| Flow (stake.lido.fi) | Request |
|---|---|
| Stake ETH | stETH `submit(referral)` |
| Stake WETH | WETH `withdraw(amount)`, then stETH `submit(referral)` |
| Wrap ETH into wstETH | WstETHReferralStaker `stakeETH(referral)`; also ETH sent straight to wstETH (`receive()`) |
| Wrap stETH | stETH `approve(wstETH, amount)`, wstETH `wrap(amount)` |
| Unwrap wstETH | wstETH `unwrap(amount)` |
| Request a withdrawal | stETH / wstETH `approve(WithdrawalQueue)` then `requestWithdrawals` / `requestWithdrawalsWstETH`; or EIP-712 `Permit` (spender: the queue) then `requestWithdrawalsWithPermit` / `requestWithdrawalsWstETHWithPermit` |
| Claim a withdrawal | WithdrawalQueue `claimWithdrawals(ids, hints)`; also `claimWithdrawal(id)` and `claimWithdrawalsTo(ids, hints, you)` |
| Wrap / unwrap on Optimism and Unichain | wstETH `approve(L2 stETH)`, L2 stETH `wrap(wstETH amount)` / `unwrap(stETH amount)` |
| Stake on Optimism, Base, Arbitrum, Linea | WETH `approve(receiver)`, receiver `fastStakeReferral(ETH or WETH, amount, minAmountOut, referral)` |
| Batched approve + action (EIP-5792) | `wallet_sendCalls` of the above, simulated in order |

Everything else is refused, including `personal_sign`.

## What the policy guarantees

On top of [the shared guarantees](../GUARANTEES.md#what-every-policy-guarantees):

1. **Only Lido's contracts, only the widget's functions.** Each contract is allowlisted per
   chain, and on each only the selectors listed above. unstETH NFT transfers and approvals,
   stETH / wstETH transfers, and `submit` by plain ETH transfer to stETH are refused.
2. **Staking pays you the staking token.** `submit` must leave you with more stETH; `stakeETH`
   and ETH sent to wstETH with more wstETH; a fast stake with at least `minAmountOut` wstETH
   (which must be non-zero). You lose at most the ETH (or WETH) the call says.
3. **Referrals are Lido's own.** The referral must be the zero address, the widget's default
   (`0x11d0…11d0`) or its IPFS build's, or one in `LIDO_REFERRALS`. `LIDO_ANY_REFERRAL=true`
   allows partners' `?ref=` links; a referral moves no value either way.
4. **Wraps and unwraps are capped.** You pay at most the amount in the call (plus 2 wei for
   stETH's share rounding) and must receive the other token.
5. **Withdrawal requests are yours.** `_owner` is you (or zero, which the queue reads as you).
   You pay at most the summed amounts and must receive an unstETH NFT. A permit inside the call
   must be for exactly that sum and expire within 2 days.
6. **Withdrawal permits only for the queue.** An EIP-712 `Permit` is signed only for stETH or
   wstETH on Ethereum (domain `verifyingContract` is the token, `chainId` 1), owner you, spender
   the WithdrawalQueue, deadline at most 2 days away (the widget uses one day).
7. **Claims pay you.** `claimWithdrawalsTo` must name you. The simulation must show you receiving
   ETH, and only the claimed NFTs may leave your account.
8. **Approvals only to Lido.** stETH to wstETH or the queue; wstETH to the queue; L2 wstETH to the
   L2 stETH; L2 WETH to the fast-stake receiver.

## Cases that can't be guaranteed

1. **Your own choices.** The amount you stake, wrap or withdraw, and the decision to stake at
   all, are yours; so is a low `minAmountOut` on a fast stake.
   - Mitigation: `minAmountOut` must be non-zero and is checked against the simulation.
2. **stETH is a rebasing token.** Balances move with oracle reports, and a negative report
   (slashing) lowers them. Transfers round 1-2 wei.
   - Mitigation: a 2 wei slack on stETH caps; nothing for rebases.
3. **Withdrawals are executed later.** A request is finalized by Lido's oracle days later; the
   ETH you can claim may be less than requested if the protocol takes losses (bunker mode).
   - Mitigation: none. The request itself only mints you the NFT.
4. **Permits are used later.** A signed withdrawal permit is an allowance for the queue that
   anyone holding the signature can submit until its deadline. The queue only pulls for the
   signer's own request (`permit(msg.sender, …)`), but a front-run `permit` makes the user's
   transaction revert (griefing).
   - Mitigation: spender is the queue, deadline at most 2 days; the value isn't bounded in the
     typed data (the request amount isn't part of it).
5. **Fast stake prices.** The L2 receiver pays from Lido's liquidity pool at an oracle price;
   the oracle and pool are trusted.
   - Mitigation: the user's `minAmountOut`, checked statically and in the simulation. The fast
     stake has not been replayed on a fork in this repository's tests.
6. **State drift.** Stake limits, pauses, and pool liquidity can change between simulation and
   inclusion.
   - Mitigation: the contracts revert; nothing is lost but gas.
7. **Upgradeable contracts.** stETH, the WithdrawalQueue, the L2 tokens and receivers are
   proxies governed by the Lido DAO.
   - Mitigation: none; Lido's contracts are trusted as deployed.
8. **Refused on purpose.** The widget's third-party integrations (CoW swaps, DEX withdrawals,
   Earn vaults: Mellow / Veda), the L2 `slowStake` (CCIP), bridging, Dual Governance escrow
   locking, and testnets. They need their own policies (CoW belongs to the swaps policies).
9. **Smart-wallet batches.** `wallet_sendCalls` is simulated call by call from the account; a
   smart account's own logic isn't modeled. Contracts can't sign permits; the widget batches
   `approve` instead, which is signed.
