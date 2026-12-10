# CoW Swap

Policy: `src/apps/cow/`. Chains: Ethereum (1), BNB (56), Gnosis (100), Polygon (137), Base (8453),
Arbitrum (42161), Avalanche (43114). Addresses and their sources: `src/apps/cow/addresses.rs`.

## What is signed

| Flow (swap.cow.fi) | Request |
|---|---|
| Swap or limit order (an off-chain order filled later by a solver) | EIP-712 `Order` for GPv2Settlement |
| Cancel an order (off-chain, free) | EIP-712 `OrderCancellations` / `OrderCancellation` |
| Gasless approval (attached to the order as a permit pre-hook) | EIP-712 EIP-2612 or DAI `Permit` for GPv2VaultRelayer |
| First-time token approval | ERC-20 `approve(GPv2VaultRelayer, amount)` |
| Sell native ETH (or xDAI, POL, BNB, AVAX) | CoWSwapEthFlow `createOrder(order)` |
| Cancel a native-token order (refund) | CoWSwapEthFlow `invalidateOrder(order)` (current and legacy v1 contract) |
| Cancel an order on-chain | GPv2Settlement `invalidateOrder(uid)` |
| Pre-signed order (smart accounts), opt-in | GPv2Settlement `setPreSignature(uid, signed)` |
| Wrap or unwrap the native token | wrapped native `deposit()` / `withdraw(amount)` |
| Batched approve + order (EIP-5792) | `wallet_sendCalls` of the above, simulated in order |

Everything else is refused, including `personal_sign`.

## What the policy guarantees

On top of [the shared guarantees](../GUARANTEES.md#what-every-policy-guarantees):

1. **Orders are for CoW Protocol on this chain.** The EIP-712 domain is `Gnosis Protocol` / `v2`,
   the request's chain, and GPv2Settlement. The `Order` type is exactly GPv2Order's 12 fields,
   so a look-alike type with another hash is refused.
2. **What you buy comes to you.** An order's `receiver` is you, or zero (which the settlement
   reads as the owner, the signer: you). An eth-flow order's `receiver` is you (the contract
   refuses zero).
3. **Orders trade plain ERC-20 balances.** `sellTokenBalance` and `buyTokenBalance` are `erc20`:
   no Balancer vault balances, which rely on relayer approvals the frontend never sets up.
4. **No signed fee, no zero amounts.** `feeAmount` is 0, as in every order CoW's API accepts
   today. `sellAmount` and `buyAmount` are non-zero, so an order always names a limit price.
   The settlement contract enforces that limit price on every fill, whatever the solver does.
5. **Bounded lifetime.** An order's `validTo` is in the future and at most a year away (the
   frontend's longest limit order). An eth-flow order's is at most 13 hours away (the swap
   deadline setting allows 12).
6. **Approvals only to the vault relayer.** ERC-20 approvals and EIP-2612 / DAI permits may only
   go to GPv2VaultRelayer, which can only move tokens inside a settlement, for orders the owner
   signed. Permits are from you and expire within 5 years (the frontend's permit duration).
7. **Native-token orders pay exactly the order.** `createOrder` sends exactly `sellAmount`, only
   to the current eth-flow contract, and the simulation must show the ETH going there and
   nowhere else. Buying the native or wrapped native token through eth-flow is refused (the
   frontend wraps instead).
8. **Cancellations touch only your orders.** Every uid in an off-chain cancellation, and the uid
   of `invalidateOrder` / `setPreSignature`, encodes you as its owner.
9. **Pre-signing is off by default.** `setPreSignature(uid, true)` authorizes an order the
   request doesn't contain. It is refused unless `COW_ALLOW_PRE_SIGN=true`, and even then only
   for your own uid with a `validTo` at most a year away. Revoking is always allowed.

## Cases that can't be guaranteed

1. **The price you chose.** A limit order at a bad price, or a swap with high slippage, is a
   legitimate CoW order.
   - Mitigation: none beyond the order's own limit price, which the settlement enforces.
2. **`appData` is only a hash.** The order signs `keccak256` of an app-data JSON document,
   which carries the partner fee, slippage, referrer, UTM tags, pre/post hooks (permits,
   CoW Shed calls, flash loans) and bridging instructions. The wallet only sees the hash, so the
   policy can't read any of it.
   - Mitigation: hooks run from CoW's HooksTrampoline, not from your account, so they can only
     use authority you grant separately (each permit is its own request, checked above).
     Partner and protocol fees come out of the surplus above your limit price, never below it.
     A signer that wants more could resolve the hash through CoW's API
     (`GET /api/v1/app_data/{hash}`) and apply the same rules to the document; this example
     doesn't make network calls in `inspect`.
3. **Orders are filled later.** The solver, the route and the fill price within your limit are
   decided after signing, possibly in several fills for partially fillable orders.
   - Mitigation: the settlement contract checks the limit price and `validTo` on every fill, and
     sends the bought tokens to the receiver (you).
4. **Pre-signed orders.** A uid contains only the order's digest, owner and `validTo`. The order
   itself (tokens, amounts, receiver) can't be recovered from it.
   - Mitigation: refused by default. A deployment that turns it on should fetch the order by uid
     from CoW's API and apply the order rules above before signing.
5. **`personal_sign` orders.** CoW's `eth_sign` fallback signs a bare 32-byte order digest that
   can't be decoded. Refused (fail closed).
6. **Flows refused on purpose.** Custom recipients, cross-chain swaps (whose receiver is the
   user's CoW Shed proxy), TWAP and other ComposableCoW orders (Safe-only, signed as a Safe
   transaction), Balancer-vault balances, and orders with a signed fee.
7. **Token behavior.** Fee-on-transfer, rebasing, blocklisting or pausable tokens can make an
   order unfillable or deliver less than the limit implies.
   - Mitigation: none in the policy; CoW's solvers usually decline such tokens.
8. **Permits are generous.** The frontend's permits are unlimited and last 5 years.
   - Mitigation: they can only go to the vault relayer, which only moves tokens for your own
     signed orders.
9. **Smart-wallet batches.** `wallet_sendCalls` is simulated call by call from the account. A
   smart account's own extra logic isn't modeled.
10. **Deployments change.** A new settlement, vault relayer or eth-flow contract isn't signed
    until it's added to `addresses.rs`. CoW's contracts are trusted as deployed; the settlement's
    solver allowlist is governed by CoW DAO.
