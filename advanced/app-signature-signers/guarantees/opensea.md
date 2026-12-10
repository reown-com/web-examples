# OpenSea

Policy: `src/apps/opensea/`. Chains: Ethereum (1), Optimism (10), Unichain (130), Polygon (137),
Base (8453), Arbitrum (42161), Avalanche (43114). Addresses and their sources:
`src/apps/opensea/addresses.rs`.

## What is signed

| Flow (opensea.io) | Request |
|---|---|
| List an NFT (fixed price or declining price), with marketplace and creator fees | EIP-712 Seaport 1.6 `OrderComponents` |
| Private listing (reserved for one buyer) | `OrderComponents` whose consideration also sends the listed NFT to the buyer |
| Item, collection and trait offers (WETH) | `OrderComponents` offering an ERC-20 for NFTs (criteria for collection / trait offers) |
| Bulk list or bulk offer (one signature) | EIP-712 `BulkOrder` (a merkle tree of `OrderComponents`, padded with empty orders) |
| Buy one or many (sweep) | Seaport `fulfillBasicOrder`, `fulfillBasicOrder_efficient_6GL6yc`, `fulfillOrder`, `fulfillAdvancedOrder`, `fulfillAvailableOrders`, `fulfillAvailableAdvancedOrders` |
| Accept an offer (item or collection) | the calls above, or `matchAdvancedOrders` with your counter-listing |
| Buy a private listing | `matchOrders` / `matchAdvancedOrders` with your counter order |
| Cancel listings and offers | Seaport `cancel`, `incrementCounter` |
| Validate an order on chain | Seaport `validate` (checked like signing the orders) |
| Approve OpenSea for a collection, or WETH / a payment token | `setApprovalForAll` / `approve` to OpenSea's conduit |
| Wrap / unwrap ETH (offers are in WETH) | WETH `deposit()` / `withdraw(amount)` |
| Sign in | `personal_sign` of an EIP-4361 (SIWE) message for `opensea.io` |
| Batched approve + action (EIP-5792) | `wallet_sendCalls` of the above, simulated in order |

Everything else is refused.

## What the policy guarantees

On top of [the shared guarantees](../GUARANTEES.md#what-every-policy-guarantees):

1. **Only Seaport 1.6, only OpenSea's setup.** Signatures must use the domain `Seaport` / `1.6`
   with Seaport 1.6 as `verifyingContract` on the request's chain, and declare exactly Seaport's
   EIP-712 types, so the fields read are the fields signed. Orders use no zone or OpenSea's
   signed zone (plus zones configured in `OPENSEA_ALLOWED_ZONES` for collections that require
   their own), no conduit or one of OpenSea's two conduits, and are never contract orders.
2. **Every order in a bulk tree is decoded.** A `BulkOrder` signature authorizes every leaf. All
   `2^height` leaves are read; each is either seaport-js's all-zero padding (no offerer, moves
   nothing, can't be validly signed) or a real order that must pass every rule below. One bad
   leaf refuses the whole signature, and the reason names it. Trees above height 12 (4096
   leaves) are refused.
3. **Listings pay you, fairly.** The offer is NFTs with fixed ids and amounts (no "any token
   from this collection"). The consideration pays you in one currency OpenSea trades on that
   chain (ETH or WETH; WAVAX on Avalanche; WETH on Polygon; plus `OPENSEA_PAYMENT_TOKENS`). Your
   share is at least the gross minus fees: OpenSea's fee recipient takes at most
   `OPENSEA_MAX_FEE_BPS` (2.5% by default) and anyone else at most the collection's creator fee
   (exact recipients and bps from the floor feed when known, otherwise 10% in total). An NFT in
   the consideration is allowed only as a private listing: the same NFT you list, to the named
   buyer. Swaps (an NFT to you) and any other NFT are refused.
4. **Offers get you the NFT.** An offer gives one currency and asks for NFTs sent to you. Fees
   come out of the offer, capped like listings. An offer that gets you no NFT is refused.
5. **Prices against the floor (best effort, see [pricing](../src/apps/opensea/pricing.rs)).** A
   sale (listing, counter-listing, accepted offer) must gross something, at least
   `OPENSEA_MIN_PRICE_WEI` (0.00001 ETH) in ETH, and, when the collection is in the floor feed
   (`OPENSEA_COLLECTIONS`), no more than `OPENSEA_MAX_BELOW_FLOOR_BPS` (50%) below the floor
   times the units sold. A purchase or offer may cost at most `OPENSEA_MAX_ABOVE_FLOOR_BPS`
   (100%) above the floor. With `OPENSEA_REQUIRE_FLOOR=true`, trades the feed can't value are
   refused.
6. **Orders end.** End time in the future and at most 190 days away (OpenSea's longest
   duration is 6 months); start before end.
7. **Purchases deliver to you, and cost at most the price.** The `recipient` is you (or zero,
   meaning you). Each payment item of a listing you fill caps what you may lose of that
   currency; ETH sent must cover the orders and be used by them. A listing that also asks for an
   NFT is refused. The simulation must show you receiving at least one of the NFTs.
8. **Accepting an offer gives only what it asks, and pays you.** Your NFTs may leave only as the
   offer's consideration (ids from the criteria resolvers for collection and trait offers). The
   fees it charges you are capped, the gross isn't far below the floor, and for every offer whose
   NFTs left your account, the simulation must show you netting its proceeds.
9. **Your orders inside a transaction are checked like signatures.** Seaport doesn't need a
   signature for orders whose offerer is the caller: `matchOrders`, `matchAdvancedOrders` and
   `validate` orders from you pass the listing / offer rules above. A match must contain your
   order; a counter order (private-listing purchase) is allowed only if another order in the
   match sends you an NFT, and its payment is checked against the floor.
10. **Approvals only to OpenSea's conduits.** `setApprovalForAll`, ERC-721 `approve` and ERC-20
    `approve` may grant only to OpenSea's conduits (not even to Seaport itself). Revocations
    always pass. The simulation refuses any `ApprovalForAll` to another operator.
11. **Seaport and the conduit keep nothing.** Both are transit: neither may end with your funds.
12. **Sign-in is for OpenSea.** `personal_sign` is only a SIWE message whose domain is
    `opensea.io` (`OPENSEA_DOMAIN`), whose URI is on it, whose account is yours, on one of the
    chains above.

## Cases that can't be guaranteed

1. **The true value of an NFT.** A listing is a price the user chose. Without a floor feed the
   policy only refuses sales for (nearly) nothing and fees above the caps; a 1-ETH listing of a
   100-ETH NFT is signed. With a feed, a floor is a collection average: a rare item listed at
   the floor, or a trait offer below it, isn't detected.
   - Mitigation: the floor feed and its thresholds; `OPENSEA_REQUIRE_FLOOR=true` for deployments
     that would rather refuse than guess. The feed is only as fresh and honest as its source.
2. **Currencies the feed can't value.** Listings in USDC or other configured tokens are checked
   structurally (who's paid, fee shares) but not against floors.
   - Mitigation: `OPENSEA_REQUIRE_FLOOR=true` refuses them.
3. **Creator fee recipients.** Without the collection's creator fees in the feed, any address
   may take up to 10% of a sale as a "creator fee".
   - Mitigation: list creator fees in the feed (OpenSea's collection API returns them); then
     only those recipients, within their bps, are signed.
4. **Orders are filled later, by someone else.** A signed listing or offer stays valid until it
   ends, is filled or cancelled. The fill can't be simulated at signing time; the floor can move.
   - Mitigation: Seaport enforces every consideration item; end time capped at 190 days;
     cancellation is always signed.
5. **Bulk signatures cover every leaf.** The policy checks them all, but the user may not see
   them all in the wallet.
   - Mitigation: every leaf passes the same rules as a single order; height capped at 12.
6. **Zones.** OpenSea's signed zone (and configured collection zones) run code at fill time. A
   zone can make an order unfillable; it can't redirect consideration.
   - Mitigation: only OpenSea's zone and explicitly configured ones.
7. **Buying a bad NFT.** A purchase of a worthless or fake collection, or above its value
   without a feed, is the user's choice. NFT contracts can also misbehave (fake transfer events,
   blocklists, pausing).
   - Mitigation: the simulation must show the NFT arriving in the user's account; the purchase
     cap with a feed.
8. **State drift.** A listing can sell between simulation and inclusion; `fulfillAvailable…`
   then skips it. Prices on declining-price listings move with time.
   - Mitigation: Seaport refunds unspent ETH; caps are the orders' largest amounts.
9. **Approvals outlive the request.** A conduit approval lets OpenSea's conduit move the
   collection for any valid Seaport order the user signs later.
   - Mitigation: only OpenSea's conduits; every later order goes through this policy.
10. **Upgradeable or replaced contracts.** Seaport and the conduits are immutable; OpenSea's
    signed zone and fee recipient are OpenSea's. A new Seaport version or conduit is refused
    until it's added to `addresses.rs`.
11. **Refused on purpose.** Seaport 1.5 and older orders; OpenSea's alternate-protocol chains
    (Gunzilla, Somnia, MegaETH); swaps (NFT for NFT); criteria listings; buying for another
    recipient (the frontend's gift option); OpenSea drops and mints (SeaDrop); token swaps;
    cross-chain purchases; contract orders; native-token offers in signatures; Seaport calls
    OpenSea doesn't make.
12. **Smart-wallet batches.** `wallet_sendCalls` is simulated call by call; a smart account's
    own extra logic isn't modeled.
