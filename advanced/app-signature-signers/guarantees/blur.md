# Blur

Policy: `src/apps/blur/`. Chains: Ethereum (1). Addresses and their sources:
`src/apps/blur/addresses.rs`.

blur.io closed its interface on 2026-11-12, and Blend stopped matching new loans the same day
(Blur's announcement, https://x.com/blur_io/status/2109735810857861203). The contracts still run,
and users still need to get their ETH, NFTs and approvals out. So the policy has two modes:

- **Default (exit only).** Withdrawals, repayments, lender exits, cancels and revocations.
  Anything that opens a new position is refused with `blur_trading_closed`. After the shutdown,
  a request to sign a Blur listing, bid or approval can only come from a phishing site.
- **`BLUR_TRADING=true`.** Adds purchases, selling into bids, BlurPool deposits, delegate
  approvals and single V1 orders, for a deployment that still serves Blur trading (an archived
  frontend, or another app built on Blur's contracts).

## What is signed

| Flow | Request | Mode |
|---|---|---|
| Withdraw ETH from the Bid Pool | BlurPool `withdraw(amount)` | always |
| Cancel listings and bids | V1 `cancelOrder(s)`, `incrementNonce`; V2 `cancelTrades`, `incrementNonce` | always |
| Cancel loan offers | Blend `cancelOffer(s)`, `incrementNonce` | always |
| Repay a loan and get the NFT back | Blend `repay(lien, lienId)` | always |
| Lender: call a loan, seize a defaulted NFT | Blend `startAuction`, `seize` | always |
| Revoke Blur | `setApprovalForAll(delegate, false)`, ERC-20 `approve(…, 0)`, `ExecutionDelegate.revokeApproval()` | always |
| Deposit ETH into the Bid Pool | BlurPool `deposit()` / `deposit(you)` | trading |
| Approve Blur for a collection | `setApprovalForAll` to the V1 or V2 delegate, `ExecutionDelegate.grantApproval()` | trading |
| Buy (sweep) | V2 `takeAsk`, `takeAskSingle`, `takeAskPool`, `takeAskSinglePool` | trading |
| Sell into bids | V2 `takeBid`, `takeBidSingle` | trading |
| List or bid with a single V1 order | EIP-712 V1 `Order` | trading |
| Batched calls (EIP-5792) | `wallet_sendCalls` of the above, simulated in order | as above |

Everything else is refused.

## What the policy guarantees

On top of [the shared guarantees](../GUARANTEES.md#what-every-policy-guarantees):

1. **Only Blur's contracts.** The Blur Exchange (V1) and V2 proxies, BlurPool, Blend and the
   V1 execution delegate, from Blur's contracts page; the V2 delegate and V1 matching policies
   from the verified constructor arguments of Blur's own implementations.
2. **Withdrawals go to you.** `withdraw` takes from your BlurPool balance and pays your account;
   the simulation caps the BlurPool loss at the amount.
3. **Repaying is for your loan.** `repay` is signed only if you are the lien's borrower (anyone
   can repay any lien, which would hand the NFT to someone else for your ETH). You pay at most
   the debt (continuous interest at the lien's rate, plus 1%), and the simulation must show the
   NFT coming back to you.
4. **Lender actions are yours.** `startAuction` and `seize` only for liens whose lender is you;
   seized NFTs come to you.
5. **Cancels and revocations always pass.** They move nothing.
6. **Purchases (trading).** `tokenRecipient` is you; ETH sent is at most the listings' prices
   plus the taker fee, and BlurPool spent at most `amountToWithdraw`; each listing's price is
   checked against the floor feed; the simulation must show you receiving at least one NFT.
7. **Selling into bids (trading).** Your NFTs leave only as the taker token ids; the bid's maker
   fee (creator fee) and the taker fee are capped ([pricing](../src/apps/opensea/pricing.rs):
   exact creator recipients when the feed knows them, 10% otherwise; taker fee only to
   `BLUR_FEE_RECIPIENTS` within `BLUR_MAX_FEE_BPS`); the gross isn't far below the floor; and the
   simulation must show you netting the price minus those fees and a protocol fee of up to
   `BLUR_MAX_FEE_BPS`.
8. **Single V1 orders (trading).** Domain `Blur Exchange` / `1.0` on the V1 proxy, exactly
   Blur's `Order` and `Fee` types; you are the trader; listings use Blur's listing policy and
   are paid in ETH or WETH; bids use the collection-bid policy and BlurPool; one ERC-721; fees
   capped; price checked against the floor (listings: not far below, never ~0; bids: not far
   above); expiry at most 190 days; no extra parameters beyond the oracle flag.
9. **Approvals only to Blur's delegates**, and only in trading mode.

## Cases that can't be guaranteed

1. **Bulk and V2 orders hide their listings.** A V1 bulk signature (`Root`) and every V2 `Order`
   sign a merkle root of listings (token, amount, price) that the typed data doesn't contain.
   The signer can't decode the leaves, so it can't tell a fair listing from a 0-price one.
   - Mitigation: refused in both modes (`blur_hidden_listings`). This is how blur.io listed and
     bid since 2023, so trading mode can fill orders (on chain, where listings are revealed with
     their proofs) but can't create V2 ones.
2. **Blend lending.** `LoanOffer` signatures, `borrow`, refinancing and buy-to-borrow are
   refused: Blend no longer matches loans, and their terms are executed later against an
   oracle. Existing loans can still be repaid, called and seized.
   - Mitigation: none needed for exits; lenders who still refinance on chain must use another
     tool.
3. **The true value of an NFT** (trading mode). Without a floor feed the policy only refuses
   sales for (nearly) nothing and fees above the caps.
   - Mitigation: `BLUR_COLLECTIONS` floor feed, `BLUR_REQUIRE_FLOOR=true`.
4. **The protocol fee** is set on chain by Blur's governance and isn't in the calldata.
   - Mitigation: the proceeds check leaves room for at most `BLUR_MAX_FEE_BPS`; a higher fee
     fails the check (fail closed).
5. **Interest on repayment.** The debt is computed on chain; the cap is an upper bound, not the
   exact amount.
   - Mitigation: the simulation shows the actual debt paid to the lender, and the NFT returned.
6. **Upgradeable contracts.** Blur's contracts are UUPS proxies; Blur reportedly disabled the
   upgrade rights of the multisigs governing them after the shutdown.
   - Mitigation: the simulation runs against the live implementation.
7. **Oracle-gated orders.** V2 fills and V1 orders with the oracle flag need Blur's oracle
   signature; if the oracle no longer signs, they can't be filled.
   - Mitigation: none needed: an unfillable order moves nothing.
8. **Refused on purpose.** V1 `execute` / `bulkExecute` fills (blur.io used V2 since 2023), the
   Blur aggregator (BlurSwap), ERC-1155 V1 orders, deposits for someone else, any Blur flow on
   another chain (Blast is not covered).
9. **Smart-wallet batches.** `wallet_sendCalls` is simulated call by call; a smart account's own
   extra logic isn't modeled.
