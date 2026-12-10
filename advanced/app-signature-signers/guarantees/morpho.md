# Morpho

Policy: `src/apps/morpho/`. Chains: Ethereum (1), Optimism (10), Unichain (130), Polygon (137),
Base (8453), Arbitrum (42161). Addresses and their sources: `src/apps/morpho/addresses.rs`
(contracts from Morpho's address registry; vaults and markets Morpho lists in its app).

## What is signed

| Flow (app.morpho.org) | Request |
|---|---|
| Lend to a market, borrow, repay, withdraw, move a borrow | `BlueBundlesV1` `…Supply`, `…SupplyCollateralAndBorrow`, `…RepayAndWithdrawCollateral`, `…Withdraw`, `…MigrateBorrowPosition` |
| Earn: deposit into, withdraw from or move between vaults | `VaultBundlesV1` `…Deposit`, `…Withdraw`, `…Migrate` |
| Exit an illiquid vault | `VaultExitBundlesV1` `…InKindRedemptionVaultV1`, `…InKindRedemptionVaultV2`, `…ForceWithdrawVaultV2` |
| Leverage (0x) | `ZeroExLeverageBundlesV1` `…Lever`, `…Delever`, `…Close` |
| Direct market calls | Morpho Blue `supply`, `withdraw`, `borrow`, `repay`, `supplyCollateral`, `withdrawCollateral` |
| Direct vault calls | ERC-4626 `deposit`, `mint`, `withdraw`, `redeem` on a listed vault |
| Authorize the Bundles | Morpho Blue `setAuthorization`; EIP-712 `Authorization` |
| Approvals | ERC-20 `approve` to Morpho Blue, a Bundles contract, a listed vault or Permit2; EIP-712 `Permit` and Permit2 `PermitTransferFrom` to a Bundles contract |
| Wrap or unwrap ETH | WETH `deposit()` / `withdraw(amount)` |
| Batched approve + action (EIP-5792) | `wallet_sendCalls` of the above, simulated in order |

Everything else is refused, including `personal_sign`.

## What the policy guarantees

On top of [the shared guarantees](../GUARANTEES.md#what-every-policy-guarantees):

1. **Only listed markets and vaults.** Morpho Blue markets and vaults are permissionless: anyone
   can create a market with a rigged oracle, or a vault whose curator allocates into one, and
   take what is supplied. Every market (by id, `keccak256(MarketParams)`) and vault a request
   names must be one Morpho lists in its app.
2. **Only Morpho's contracts.** Calls go to Morpho Blue, the chain's four Bundles contracts or
   a listed vault. The Bundles act for `msg.sender` only, so positions and proceeds are yours.
3. **Positions are yours.** In direct Morpho Blue and vault calls, `onBehalf`, `receiver` and
   `owner` are you, and no callback data is passed.
4. **No referral fees.** app.morpho.org charges none; any `referralFeePct` is refused.
5. **You pay at most what the calldata says.** Supplies, collateral, deposits and repays are
   capped by their amounts; ETH only goes to a wrapped-native leg, for exactly its amount.
   Third parties may gain nothing but listed vault shares (the curator's fee shares, a V2
   vault's adapter holdings) and, on a 0x leverage route, the token being sold.
6. **Public reallocations are bounded.** Only from listed vaults, only into the market you
   borrow from or withdraw from, with total penalties at most 1% of the amount.
7. **Authorizations only to the Bundles.** `setAuthorization` and `Authorization` signatures
   may only authorize the chain's Bundles contracts; revoking always passes. Signatures name you
   as the authorizer or owner, a Bundles contract as spender, and expire within a day. Bundle
   deadlines are at most a day ahead.

## Cases that can't be guaranteed

1. **Listed isn't risk-free.** A listed market or vault can still lose money (bad debt, oracle
   failure, curator decisions).
   - Mitigation: none; that is the risk you choose to take.
2. **The listing changes.** Morpho lists and delists markets and vaults; the tables are a
   snapshot (2026-12-10). New ones are refused until regenerated; delisted ones stay signed.
   - Mitigation: regenerate the tables from Morpho's API.
3. **Share-based amounts.** Repaying, withdrawing or redeeming by shares (the interface's "max")
   moves amounts that follow the share price, not a calldata cap.
   - Mitigation: only Morpho Blue or the vault can receive them; nobody else may gain.
4. **Slippage and share price.** `maxSharePriceE27`, `maxLtv` and the 0x `minReceived` are the
   interface's choice; the policy doesn't second-guess them.
   - Mitigation: the contracts enforce them on-chain.
5. **0x routes are opaque.** The leverage bundles' `swapData` isn't decoded.
   - Mitigation: the simulation shows what you lose and receive; only the sold token may reach
     third parties; the bundle enforces `minReceived`.
6. **The Bundles authorization is standing.** Once authorized, a Bundles contract can act on
   your Morpho Blue positions in any later transaction you send to it.
   - Mitigation: only Morpho's Bundles, which only act for `msg.sender`.
7. **Permits are used later.** A permit can be submitted by anyone until its deadline.
   - Mitigation: only to the Bundles, which pull only for `msg.sender`; one-day deadline.
8. **Refused on purpose.** Bundler3 and its adapters (the previous interface's batches), the
   older Bundler (v2), Midnight bundles, rewards claims (Merkl, Universal Rewards Distributor),
   referral fees, reallocations in a borrow migration, Morpho Blue callbacks and
   `setAuthorizationWithSig` sent as a transaction, chains not listed above, and unlisted markets
   and vaults.
9. **Smart-wallet batches.** `wallet_sendCalls` is simulated call by call from the account. A
   smart account's own extra logic isn't modeled.
