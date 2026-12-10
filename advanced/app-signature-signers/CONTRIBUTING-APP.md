# Adding an app

Each app is one module and one registration line. Shared code (`src/` outside `src/apps/<app>/`,
`Cargo.toml`, `GUARANTEES.md`) is left alone, so several apps can be added in parallel. If an
app really needs a shared change, make it a separate, small commit and say why in the PR.

Read `src/apps/uniswap/` first: it is the reference for everything below.

## 1. Files

```
src/apps/<app>/mod.rs          the policy: `pub fn policy()`, the `AppPolicy` impl
src/apps/<app>/addresses.rs    contracts per chain, each with its source URL
src/apps/<app>/<flow>.rs       one decoder per contract family (optional, as needed)
src/apps/<app>/tests.rs        static tests (no RPC)
tests/fork_<app>.rs            fork tests against real transactions
guarantees/<app>.md            what the policy guarantees, and what it can't
```

`<app>` is a lowercase Rust identifier: `oneinch`, `cow`, `morpho`, `aave`, `safe`, `curve`,
`rocketpool`, `lido`, `seaport`, `blur`, `across`, `stargate`, `eigenlayer`, `etherfi`,
`pendle`, `sky`, `compound`.

## 2. Registration: one line

In `src/apps/mod.rs`, add the module name to the list, in alphabetical order:

```rust
apps! {
    oneinch,
    uniswap,
}
```

This declares `pub mod oneinch;` and makes `APP=oneinch` build it.

## 3. The policy

`src/apps/<app>/mod.rs` exposes:

```rust
pub fn policy() -> anyhow::Result<Arc<dyn AppPolicy>>
```

It reads the app's own environment variables, prefixed with the app id in upper case
(`ONEINCH_*`), and returns the policy. The trait (`src/policy.rs`):

```rust
pub trait AppPolicy: Send + Sync + 'static {
    fn id(&self) -> &'static str;                 // "oneinch"
    fn chains(&self) -> Vec<u64>;                 // requests on other chains are refused first
    fn connect(&self, req: &ConnectRequest<'_>) -> Verdict { Ok(()) }
    fn personal_sign(&self, req: &Request, message: &[u8]) -> Verdict { /* refused */ }
    fn inspect(&self, req: &Request) -> Result<Inspection, Rejection>;
    fn evaluate(&self, req: &Request, inspection: &Inspection, sim: &SimulationResult) -> Verdict {
        crate::filters::flows::check(req.account, &inspection.expect, sim)
    }
}
```

`inspect` gets a normalized [`Request`](src/request.rs): `chain_id`, `account`, `now` (use it, not
the system clock), and an `Action`:
- `Transactions { calls }`: `eth_sendTransaction` (one call) or `wallet_sendCalls` (a batch).
  Contract creation and EIP-7702 are already refused.
- `TypedData(td)`: `td.typed` (alloy `TypedData`, already hashable) and `td.raw` (JSON).
- `PersonalSign` and `Informational` never reach `inspect`.

For transactions, `inspect` must:
1. match `call.to` against the app's contracts for `req.chain_id`, and decode the calldata with
   `sol!` bindings. Refuse unknown selectors.
2. apply the shared filters (`src/filters/`) to the decoded values: recipients, deadlines,
   value, approvals.
3. fill `Inspection.expect` with what the simulation may show:
   - `counterparties`: contracts that may gain value (vaults, pools, staking contracts, bridges);
   - `transit`: routers that must end with nothing of the user's;
   - `spenders`: who the user may approve;
   - `max_outflow`: per asset, the most the user may lose (`allow_outflow(asset, cap)`);
   - `fee_recipients`: fee addresses, with a cap in basis points;
4. set `simulate: true` (always, for transactions).

For typed data, `inspect` decides on its own: nothing is simulated.

Override `evaluate` only to add checks (call the default `flows::check` too), e.g. "the user
receives at least X of the output token", or facts only the simulation reveals (Uniswap uses
`Inspection.app_data` to pass position caps from `inspect` to `evaluate`).

Refuse with `Rejection::new(codes::…, reason)`. Use the shared codes in `policy::codes`. For an
app-specific reason, use a code prefixed with the app id (`"oneinch_unknown_executor"`).

## 4. Shared filters

| Need | Use |
|---|---|
| Chain, contract, selector allowlists | `filters::chain`, `filters::contract`, `filters::selector` |
| Recipient is the user | `filters::recipient(account, r, &[also_allowed], "what")` |
| Value | `filters::no_value`, `filters::value_at_most` |
| Deadlines | `filters::deadline(now, deadline, max_ahead, "what")` |
| ERC-20 / ERC-721 / ERC-1155 approvals, Permit2 `approve` | `filters::tokens::check_approval(call, &spenders)` (revocations always pass) |
| WETH wrap / unwrap | `filters::tokens::decode_wrap` |
| EIP-712 domain (chain id and verifying contract) | `filters::typed_data::check_domain` |
| Permit2 signatures | `filters::typed_data::permit2`, `check_permit2_allowance` |
| EIP-2612 / DAI permits | `filters::typed_data::erc20_permit`, `check_erc20_permit` |
| Typed-data fields | `typed_data::field_address(v, "witness.info.swapper")`, `field_u256`, `field_array` |
| Cross-chain legs | `filters::cross_chain::check_leg` |
| Simulation checks | `filters::flows::check` |

Shared ABI bindings are in `src/abi.rs` (ERC-20, ERC-721, WETH, Permit2), and wrapped native
tokens per chain are in `src/chains.rs`. App-specific bindings stay in the app's module.

## 5. Patterns

**Off-chain orders (EIP-712): CoW Swap, 1inch, Seaport/OpenSea, Blur, UniswapX.** The signature
is executed later, by someone else, and can't be simulated. In `inspect`:
1. `check_domain(td, chain_id, &[settlement or exchange contract])`. The `verifyingContract` must
   be the app's contract on this chain.
2. Check the type: `td.primary_type()` and, for strictness, the field names in `td.raw["types"]`.
3. Check the order by field name: the owner or maker is `req.account`; the receiver of what the
   user buys is the user (CoW `receiver` of zero means the owner); the amounts are bounded; fees
   and royalty recipients (Seaport `consideration` items) are what the app's own frontend would
   create; `validTo` / `endTime` / `deadline` is bounded; there are no zones, hooks or
   pre-interactions the app doesn't use (CoW `appData` hooks, 1inch `makerTraits` extensions,
   Seaport `zone`).
4. Listings (Seaport, Blur): the user gives an NFT and receives payment. Check every
   `consideration` item that isn't to the user against the app's fee and royalty rules, and that
   the user's own consideration is at least what the frontend showed.
5. The approval the order relies on is a separate transaction. Check it with
   `check_approval`: `setApprovalForAll` only to the app's conduit or transfer helper (Seaport's
   conduit, Blur's execution delegate). The simulation also records `ApprovalForAll` events, and
   the default flow check refuses them unless the operator is in `expect.spenders`.

**Cross-chain: Across, Stargate (and any bridge).** Simulation sees only the source chain, where
the user's tokens go into the bridge contract. Decode the destination from calldata: chain id,
recipient (32 bytes for bridges that support non-EVM chains), output token and minimum output.
Then:

```rust
let leg = CrossChainLeg { destination_chain, recipient, output_token, min_output };
cross_chain::check_leg(req.account, &leg, &DESTINATIONS)?;   // chain allowlisted, recipient == user
insp.cross_chain.push(leg);
insp.expect.counterparties.insert(spoke_pool);                // the bridge may receive the input
insp.expect.allow_outflow(Asset::Erc20 { token: input }, input_amount);
```

Also check whatever else decides where funds go: Across `exclusiveRelayer`,
`fillDeadline` and `message` (refuse a non-empty `message` unless the app sends one), Stargate
`composeMsg` and `oftCmd`, and refund addresses. Native fees paid to the messaging layer
(LayerZero) are a counterparty with a `Native` cap.

**Proxies and `delegatecall`: Aave, Compound, Morpho, Safe, Pendle and Sky.** Allowlist the proxy
address users call, not the implementation. The simulation's `calls` list every frame with its
`kind` (`CALL`, `DELEGATECALL`, ...). Where it matters, check that
`sim.delegatecalls()` only target known implementations or libraries. Safe multisends are an
example: `MultiSendCallOnly` via `DELEGATECALL`, then each inner call decoded like a normal
call. A Safe transaction is EIP-712 typed data (`SafeTx`, `verifyingContract` = the Safe). Decode
its `to` / `data` / `operation` and apply the same rules as a transaction. Refuse
`operation = 1` (delegatecall) except to a known MultiSend.

**Native staking: Lido, Rocket Pool, ether.fi, EigenLayer.** The user sends ETH as `value` and
receives a liquid staking token, or a restaked position.

```rust
filters::contract(call.to, &[deposit_contract])?;
filters::selector(call, &[submitCall::SELECTOR])?;       // Lido submit(referral) / Rocket Pool deposit()
insp.expect.allow_outflow(Asset::Native, call.value);
insp.expect.counterparties.insert(deposit_contract);
```

Override `evaluate` to require that the user received the staking token
(`sim.delta(account, Asset::Erc20 { token: steth }) > 0`), then call `flows::check`. Withdrawal
requests mint an NFT to the owner (Lido's withdrawal queue, ether.fi's WithdrawRequestNFT): check
the `owner` argument is the user. The NFT shows up as an `Erc721` gain for the user, which is
allowed. Referral or operator arguments must be the app's own value or zero.

**Lending: Aave, Compound v3, Morpho, Spark.** Check `onBehalfOf` / `to` / `receiver` /
`owner` equal the user. Borrowing and withdrawing pay the user. Delegations (credit delegation,
`allow` / `setAuthorization` managers, Morpho bundler authorizations) may only go to the app's
own contracts.

**Sign-in (SIWE).** Override `personal_sign` to parse the EIP-4361 message: `domain` must be
`iss`, `uri` must be on the same host, and `chain_id` must be one of the app's chains. Refuse
everything else.

## 6. Addresses

`src/apps/<app>/addresses.rs` holds a function or table from chain id to the app's contracts.
Every address carries a comment with its source: the app's official deployments page or its
deployment JSON in the app's own GitHub repository. Never copy an address from a block explorer
label or from a third party. Use `alloy::primitives::address!`. A contract that isn't listed is
refused, so it's fine to start with fewer chains.

## 7. Tests

**Static tests** (`src/apps/<app>/tests.rs`, `#[cfg(test)] mod tests;` in `mod.rs`): build
requests with `request::parse` from a `wc_sessionRequest` JSON. For each flow, test one allowed
case. For each rule, test one refused case, and assert on the `code`. See
`src/apps/uniswap/tests.rs`. For `evaluate`, build a `SimulationResult` by hand.

**Fork tests** (`tests/fork_<app>.rs`): copy `tests/fork_uniswap.rs`.

```rust
mod common;

#[tokio::test]
async fn real_transactions_are_signed() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else { return Ok(()) };   // skipped without RPC_URL_1
    let policy = app_signature_signers::apps::<app>::policy()?;
    for (name, hash) in SIGNED {
        let verdict = common::decide(policy.clone(), &url, 1, *hash, "app.example.com").await?;
        assert!(verdict.is_ok(), "{name} ({hash}) was refused: {:?}", verdict.err());
    }
    Ok(())
}
```

`common::decide` fetches the transaction, builds the `requestJson` the frontend would send,
forks at the block before it with anvil, and evaluates at that block's timestamp. Pick real
transactions sent from the app's own frontend, one per flow (find them on the app's contracts
on Etherscan; the app's frontend usually tags calldata, e.g. 1inch's or CoW's `appData`). Name
each with its flow and block. Add negative cases: take a real transaction, change one thing an
attacker would (the recipient, the deadline, the sender), and assert the refusal code. Fork
tests need an archive node (`RPC_URL_<chain>`); they print a note and pass without one. To see
what live traffic the policy refuses, copy `tests/survey_uniswap.rs`.

Before pushing:

```sh
cargo fmt && cargo clippy --all-targets -- -D warnings && cargo test
RPC_URL_1=… cargo test --test fork_<app>
```

## 8. Guarantees template

Create `guarantees/<app>.md`:

```markdown
# <App>

Policy: `src/apps/<app>/`. Chains: <list>. Addresses and their sources: `src/apps/<app>/addresses.rs`.

## What is signed

| Flow (<app's frontend>) | Request |
|---|---|
| <user-facing flow> | <contract.function / EIP-712 type> |

Everything else is refused.

## What the policy guarantees

On top of [the shared guarantees](../GUARANTEES.md#what-every-policy-guarantees):

1. **<Short rule.>** <What is checked, and where.>

## Cases that can't be guaranteed

1. **<Case.>** <Why 100% is impossible.>
   - Mitigation: <best effort, or "none">.
```

Cover at least: the user's own bad choice, token behavior, state drift between simulation and
execution, anything executed later (orders, queued withdrawals, cross-chain delivery),
upgradeable app contracts, and every flow of the app that the policy refuses on purpose.
