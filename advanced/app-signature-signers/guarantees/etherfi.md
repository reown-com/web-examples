# ether.fi

Policy: `src/apps/etherfi/`. Chains: Ethereum (1). Addresses and their sources:
`src/apps/etherfi/addresses.rs`.

## What is signed

| Flow (app.ether.fi) | Request |
|---|---|
| Stake ETH for eETH | LiquidityPool `deposit()` / `deposit(referral)` |
| Stake ETH, WETH, stETH or wstETH for weETH | DepositAdapter `depositETHForWeETH`, `depositWETHForWeETH`, `depositStETHForWeETHWithPermit`, `depositWstETHForWeETHWithPermit` |
| Wrap and unwrap | weETH `wrap`, `wrapWithPermit`, `unwrap` |
| Queued withdrawal (no fee) | LiquidityPool `requestWithdraw`, `requestWithdrawWithPermit`; WeETHWithdrawAdapter `requestWithdraw`, `requestWithdrawWithPermit` |
| Claim a finalized withdrawal | WithdrawRequestNFT `claimWithdraw`, `batchClaimWithdraw` |
| Instant redemption (exit fee) to ETH or stETH | EtherFiRedemptionManager `redeemEEth`, `redeemWeEth`, `redeemEEthWithPermit`, `redeemWeEthWithPermit` |
| Liquid vault deposit (Liquid ETH, USD, BTC) | Teller `deposit`, `depositWithPermit` |
| Liquid vault withdrawal | BoringOnChainQueue `requestOnChainWithdraw`, `requestOnChainWithdrawWithPermit`, `cancelOnChainWithdraw`, `replaceOnChainWithdraw` |
| Token approvals for the above | ERC-20 `approve` / `increaseAllowance` |
| Gasless approvals for the above | EIP-712 `Permit` (EIP-2612) on eETH, weETH, stETH, wstETH, vault shares and vault deposit tokens |
| Batched approve + action (EIP-5792) | `wallet_sendCalls` of the above, simulated in order |

Everything else is refused, including `personal_sign`.

## What the policy guarantees

On top of [the shared guarantees](../GUARANTEES.md#what-every-policy-guarantees):

1. **Only ether.fi's contracts.** Every call goes to a contract on ether.fi's deployed-contracts
   page or a Liquid vault page (proxies, not implementations), or is a token approval. Each
   contract's functions are allowlisted by selector; anything else on them (admin functions,
   `Liquifier.depositWithERC20`, `Teller.depositAndBridge`) is refused.
2. **You get what you staked for.** After simulation, a stake must give you eETH or weETH, a wrap
   weETH, an unwrap eETH, a withdrawal request a WithdrawRequestNFT, a claim ETH, a redemption ETH
   or stETH, and a Liquid deposit the vault's shares. In a batch, an asset a later call spends
   (stake then wrap) doesn't have to remain.
3. **You pay at most what the calldata says.** ETH is capped by the call's value; eETH, weETH,
   WETH, stETH, wstETH, deposit tokens and vault shares by the call's amount; a claim may burn
   only the request NFTs it names.
4. **Withdrawals are yours.** The withdrawal request's owner (`recipient`, `_owner`) and the
   redemption's `receiver` are you. Claims pay the NFT's owner whoever calls, so a claim of a
   request that isn't yours shows ETH reaching someone else and is refused. Liquid queue requests
   are recorded for `msg.sender`; cancelling or replacing one must name you as its user.
5. **Exit fees are capped.** An instant redemption's output is ETH or stETH only. The treasury may
   take its eETH share of the exit fee only up to 5% (the contract's own `maxExitFeeInBps`) of
   what reaches it and you combined; the rest of the fee is burned.
6. **Liquid vaults: listed vault, listed asset.** The Teller must be one of the three listed vaults,
   and the deposit asset one that vault takes. A Liquid withdrawal names an asset the queue pays,
   a discount of at most 1% (the frontend sends 0; the queues allow 0.1%), and a deadline at most
   30 days ahead. Native ETH deposits pass through the Teller, which must keep nothing.
7. **Approvals only where each token is used.** eETH may be approved to weETH, the
   LiquidityPool or the RedemptionManager; weETH to the WeETHWithdrawAdapter or the
   RedemptionManager; WETH, stETH and wstETH to the DepositAdapter; a vault's deposit tokens to
   that vault; vault shares to that vault's queue. Permits follow the same table, must be from
   you, on the token's own domain on Ethereum, and expire within 3 days and 1 hour (the Liquid
   withdraw flow signs 3-day share permits).
8. **Referrals are labels.** A deposit's referral is zero, you (what the app sends), or one of
   `ETHERFI_REFERRALS`. A referral never receives funds; this stops a request from crediting a
   third party's referral program with your deposit.

## Cases that can't be guaranteed

1. **Your own choice of product.** Staking, restaking exposure, a Liquid vault's strategy, and
   choosing an instant redemption (with a fee) over a free queued withdrawal are legitimate
   ether.fi interactions.
   - Mitigation: none; the exit fee is bounded (see 5).
2. **Rates and slippage.** eETH is rebasing and weETH appreciates, so the amounts received are
   only checked to be positive. The DepositAdapter's stETH paths take `_minOutAmount` from the
   frontend, and the Liquid frontend sends `minimumMint = 0`.
   - Mitigation: the simulation shows what you would get at the current rate; the vault's
     Accountant bounds rate changes. A minimum isn't enforced, because the frontend doesn't set
     one.
3. **Anything executed later.** A queued withdrawal is finalized by ether.fi's oracle and may be
   invalidated or seized by governance (`invalidateRequest`, `seizeInvalidRequest`). A Liquid
   withdrawal is paid by Veda's solver, at the rate then, within your discount and deadline.
   - Mitigation: the request is in your name; a Liquid request past its deadline can be
     cancelled for the shares back. Timing and finalization aren't guaranteed.
4. **State drift.** Rate limits, pauses, the blacklist, the redemption watermark, and Liquid share
   locks can make a simulated success revert on-chain.
   - Mitigation: reverts move nothing.
5. **Upgradeable contracts.** The core contracts are UUPS proxies behind ether.fi's timelocks;
   Liquid modules (Teller, queue, hook) can be swapped by the vault's admin. The policy trusts
   them as deployed.
   - Mitigation: the simulation runs the current implementation, and its value flows are
     checked. Malicious later behavior isn't detected.
6. **Token behavior.** eETH's rebasing leaves 1-2 wei dust in contracts; stETH transfers round
   down by 1-2 wei; USDT and other deposit tokens can blocklist or be paused.
   - Mitigation: ether.fi contracts may keep dust (they are counterparties); a token that lies in
     its events isn't detected.
7. **Unlimited approvals and permits.** An unlimited approval to an ether.fi contract is signed.
   These contracts only pull from their caller, so another account can't spend it, but a later
   upgrade could.
   - Mitigation: approvals only go to the contract each token is used with (see 7).
8. **Refused on purpose.** weETH and Liquid vaults on L2s (Arbitrum, Base, Optimism and more),
   OFT bridging and `Teller.depositAndBridge` (cross-chain legs not decoded); the
   PriorityWithdrawalQueue (whitelisted institutions only); Liquid vaults other than ETH, USD and
   BTC (Reserve, RWA, EUR, BOLD, Midas-based); calling the Liquifier directly; membership
   (ether.fan) NFTs; ETHFI staking; eBTC and beHYPE products; rewards and KING claims; sign-in
   messages. They are refused rather than signed blind.
9. **Smart-wallet batches.** `wallet_sendCalls` is simulated call by call from the account. A
   smart account's own extra logic isn't modeled.
10. **Deployments change.** A new vault, Teller, queue or adapter isn't signed until it's added to
    `addresses.rs`. A vault that starts taking a new deposit asset is refused for that asset.
