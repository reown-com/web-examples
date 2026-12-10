# Guarantees

An App Signature tells the wallet that the app's own backend approved this exact message (`sub`)
for this domain (`iss`). These services sign only when the app's policy says the request is a
legitimate interaction with the app. This file says what that means, app by app, and lists every
case where it can't be guaranteed.

The shared part is below. Each app's section is in `guarantees/<app>.md`:

- [Uniswap](guarantees/uniswap.md)

New apps add their own `guarantees/<app>.md` from the template in
[CONTRIBUTING-APP.md](CONTRIBUTING-APP.md#guarantees-template). They don't edit this file, so
several apps can be added at once without conflicts. The list above is updated when they merge.

## What every policy guarantees

These hold for every app, because the shared engine and filters enforce them before and after
the app's own rules.

1. **Only what was checked is signed.** The policy reads the parsed `requestJson`, the string
   whose SHA-256 is `sub`. The wallet SDK drops a message whose `sub` doesn't match. So a
   compromised frontend can't get one request approved and send another.
2. **Fail closed.** An unknown method, contract, selector, router command, typed-data type or
   chain is refused. So is a transaction that can't be simulated: no simulator, an RPC error, or a
   revert.
3. **Only the app's chains and contracts.** The request's chain is allowlisted. Every contract
   called is one of the app's, listed per chain from the app's own deployment docs, or a token
   approval whose spender is one of them.
4. **Value goes only where the app sends it.** In the simulation:
   - the sender loses only the assets the decoded call allows, each within its cap;
   - nobody gains value except the sender, the app's contracts, pools the calldata names or
     that can be derived on-chain, and configured fee recipients within a basis-point cap;
   - routers end with nothing of the user's;
   - approvals go only to the app's contracts.
5. **No open-ended approvals to strangers.** ERC-20 `approve` / `increaseAllowance`, ERC-721 /
   ERC-1155 `setApprovalForAll`, Permit2 `approve`, and Permit2 / EIP-2612 signatures may grant
   only to the app's contracts. Revocations are always allowed.
6. **Off-chain signatures are bound to the app.** An EIP-712 domain's `chainId` must be the
   request's chain, and its `verifyingContract` an allowlisted app contract. Deadlines and
   expirations are bounded.
7. **Bounded in time.** Transaction deadlines, permit expirations and order deadlines have
   upper bounds, so a signed request can't be held and executed much later.
8. **No account takeover.** EIP-7702 authorizations, contract creation, `eth_sign` and raw
   transactions are refused.
9. **Blocklist.** No signature names a blocklisted address as the account, as a contract, in
   calldata or typed data, or as anyone who gains value or an approval.
10. **Connections and sign-ins name the app's domain.** `wc_sessionAuthenticate` must be for
    `iss`. Connections can be turned off (`SIGN_CONNECTIONS=false`), for apps that only want
    their identity on requests the policy checked.
11. **The key is never exposed.** It stays in KMS, and the service only calls `kms:Sign`. Each
    signature is verified against the published key before it's returned, so the `kid` always
    matches.

## What no policy can guarantee

These apply to every app. Each app's file lists its own cases too.

1. **The user's intent.** A policy can tell that a request is a real interaction with the app.
   It can't tell whether the user wanted it. A bad trade the user typed in, a scam token they
   chose, or a phishing page that drives the real app's UI all produce legitimate requests.
   - Mitigation: bounded deadlines and amounts, recipients tied to the sender, and the wallet's
     own transaction preview.
2. **The state can change between simulation and execution.** Prices move, MEV happens, a
   token's owner can pause or upgrade it, and a pool can be drained. The simulation shows the
   outcome at the latest block.
   - Mitigation: on-chain slippage limits (`amountOutMin` and the like) are enforced by the
     contracts. The policy requires deadlines.
3. **Tokens are other people's code.** Asset changes come from `Transfer` / `Approval` events. A
   token can emit misleading events, move balances without events, rebase, take a fee on
   transfer, or block transfers.
   - Mitigation: a fee-on-transfer token's fee recipient shows up as a third party gaining value,
     so the request is refused. Event-less or lying tokens aren't detected.
4. **Off-chain signatures are executed later, by someone else.** EIP-712 orders and permits
   can't be simulated when they're signed. The policy checks their contents: spender,
   recipient, amounts and deadline.
5. **Cross-chain legs.** Simulation sees only the source chain. The destination chain,
   recipient and minimum output are checked from calldata or the signed message. Delivery
   depends on the bridge.
6. **Simulation fidelity.** An anvil fork or Tenderly can differ from the real chain: precompiles,
   L2 system contracts, gas, and `block.timestamp` / `block.number`. A contract that behaves
   differently under simulation can fool the check.
7. **The app itself.** A compromise of the app's backend, policy or KMS key is out of scope: at
   that point the attacker is the app. So is an upgrade of the app's own contracts to something
   malicious.
8. **Smart-contract accounts.** The simulation impersonates the account. A smart account whose
   own logic does extra things (modules, hooks, a session key) isn't modeled beyond its
   observable value changes.
