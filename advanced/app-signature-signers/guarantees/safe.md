# Safe{Wallet}

Policy: `src/apps/safe/`. Chains: Ethereum, Optimism, BNB Chain, Gnosis Chain, Polygon, Base,
Arbitrum, Avalanche. Addresses and their sources: `src/apps/safe/addresses.rs` (Safe's
`safe-deployments` and `safe-modules-deployments` registries).

Safe{Wallet} (app.safe.global) is a dApp the owners of a Safe connect their own wallets to. Every
request below goes to an owner's wallet, on behalf of a Safe.

## What "a legitimate Safe{Wallet} interaction" can mean

A Safe is a generic wallet. Paying someone, swapping on a dApp, approving a protocol, signing a
dApp's message: all of it is a Safe doing its own business, decided by its owners in Safe{Wallet}
or in a dApp connected to the Safe through Safe{Wallet}. Safe{Wallet}'s backend can't judge that
inner intent, any more than a hardware wallet's vendor can.

So this policy guarantees the **Safe-level envelope**: that the request is a Safe operation
shaped the way Safe{Wallet} shapes them, that it runs only Safe's own code, and that it doesn't
quietly change who controls the Safe. It doesn't guarantee what the Safe does with its own funds.

## What is signed

| Flow (Safe{Wallet}) | Request |
|---|---|
| Create account | `SafeProxyFactory.createProxyWithNonce` / `createChainSpecificProxyWithNonce` / `createProxyWithCallback` (no callback), with `setup(...)` |
| Execute a transaction | `Safe.execTransaction` sent by an owner |
| Execute several queued transactions at once | `MultiSendCallOnly.multiSend` of `execTransaction`s, sent by an owner |
| Confirm a transaction (off-chain, Transaction Service) | `SafeTx` (EIP-712, domain = the Safe) |
| Sign a message for the Safe (off-chain) | `SafeMessage` (EIP-712, domain = the Safe) |
| Sign a message on-chain | `SignMessageLib.signMessage` by delegatecall, in a Safe transaction |
| Batches (Transaction Builder, swaps, Safe Apps, WalletConnect dApps) | `MultiSend` / `MultiSendCallOnly` by delegatecall, every entry decoded |
| Owners, threshold | `addOwnerWithThreshold`, `removeOwner`, `swapOwner`, `changeThreshold` on the Safe |
| Modules, guards, fallback handler | `enableModule`, `disableModule`, `setGuard`, `setModuleGuard`, `setFallbackHandler` on the Safe |
| Update the Safe | `SafeMigration.migrate*`, `SafeToL2Migration.migrateToL2` / `migrateFromV111` by delegatecall; `changeMasterCopy` (v1.1.1) |
| Spending limits (set up) | AllowanceModule `addDelegate`, `setAllowance`, `resetAllowance`, `deleteAllowance`, `removeDelegate`, from the Safe |
| Spending limits (use) | AllowanceModule `executeAllowanceTransfer` sent by the beneficiary |
| Safe{Core} 4337 | `SafeOp` (EIP-712, domain = Safe4337Module v0.2.0 / v0.3.0) |
| Proposers | `Delegate` (EIP-712, Safe Transaction Service or Safe Queue Service) |
| Sign in (notifications, Spaces) | SIWE `personal_sign` for `SAFE_DOMAIN` |

Everything else is refused, including `approveHash`, `eth_sign`, and calls to any other contract
from the owner's wallet.

## What the policy guarantees

On top of [the shared guarantees](../GUARANTEES.md#what-every-policy-guarantees):

1. **Only Safe's own code runs with the Safe's storage.** `operation = 1` (delegatecall) is
   allowed only into Safe's MultiSend, MultiSendCallOnly, SignMessageLib, SafeMigration and
   SafeToL2Migration. MultiSend entries are decoded one by one and checked with the same rules;
   MultiSendCallOnly entries are calls only; batches don't nest. At creation, `setup` may
   delegatecall only SafeToL2Setup (with an official L2 singleton) or the 4337 module setup
   (enabling only the 4337 module). Checked statically (`envelope.rs`, `creation.rs`), and again
   in the simulation: every `DELEGATECALL` the Safe makes must target one of these or an official
   singleton.
2. **It is a real Safe.** For a transaction, the simulation must show the Safe proxy delegating to
   an official singleton (v1.1.1 and v1.2.0 on Ethereum and Gnosis Chain, v1.3.0, v1.4.1, v1.5.0,
   L1 and L2). A contract that merely has an `execTransaction` function is refused
   (`safe_unknown_singleton`). Created Safes use an official factory and singleton, and the
   simulated new proxy must run one.
3. **No takeover through administration.** Calls from the Safe to itself are decoded:
   - `enableModule` only for Safe's AllowanceModule, the Safe 4337 module, or `SAFE_MODULES`. A
     module can move everything without the owners.
   - `setGuard` / `setModuleGuard` only to remove the guard or to a guard in `SAFE_GUARDS`. A
     guard can block every transaction.
   - `setFallbackHandler` only to an official handler, the 4337 module, `SAFE_FALLBACK_HANDLERS`,
     or none. The fallback handler answers EIP-1271 for the Safe, so a foreign one could make the
     Safe "sign" anything (e.g. a Permit2 drain).
   - `changeMasterCopy` only to an official singleton.
   - Owner changes: the new owner isn't zero, the sentinel or the Safe; the threshold isn't zero.
     All of them can be turned off with `SAFE_OWNER_CHANGES=false`.
   - Any other function on the Safe itself (including `approveHash`, `setup` and a nested
     `execTransaction`) is refused.
4. **No gas-refund drain.** `baseGas`, `gasPrice`, `gasToken` and `refundReceiver` must be zero,
   as Safe{Wallet} sets them, in `execTransaction` and `SafeTx`. Creation `setup` must pay nothing,
   and spending-limit transfers must pay no refund.
5. **The owner's own wallet only pays gas.** In the simulation, the owner's wallet loses nothing
   and approves nothing (`safe_owner_loses_funds`).
6. **Decoded transactions do exactly what they say.** When every call in a Safe transaction is a
   native transfer, an ERC-20 `transfer`, an approval or Safe administration, the simulation must
   show the Safe losing at most the decoded amounts, and only the decoded recipients gaining.
   Spending-limit transfers are bounded the same way.
7. **Off-chain signatures are bound to the Safe and the chain.** `SafeTx` and `SafeMessage` must
   use exactly Safe's domain (`chainId`, `verifyingContract`) on the request's chain, and exactly
   Safe's types. `SafeOp` must be for an official Safe 4337 module, with that module's EntryPoint,
   `executeUserOp` decoded through the same envelope, `initCode` checked like a creation, and no
   paymaster unless configured (`SAFE_PAYMASTERS`).
8. **Proposers and sign-ins are Safe{Wallet}'s.** `Delegate` must be on the request's chain, for
   the current hour, and name a non-zero delegate. SIWE must name `SAFE_DOMAIN`, its URI host,
   the signer's account and a supported chain.

## Cases that can't be guaranteed

1. **What the Safe does with its own funds.** Any call from the Safe to a contract other than a
   token transfer or approval (a swap, a deposit, a vote, a Safe App, a WalletConnect dApp the Safe
   is connected to) is an opaque contract interaction. It is allowed, because it is what Safes
   are for, and it can move any of the Safe's assets anywhere. Approvals from the Safe to any
   spender are allowed for the same reason.
   - Mitigation: the envelope rules above still hold; the simulation shows the outcome; the
     owners' wallets show the transaction; the shared blocklist applies to every gainer and
     spender in the simulation. An operator who wants a narrower app can disable owner changes
     and messages.
2. **Messages are opaque.** Safe{Wallet} signs a `SafeMessage` over the hash of the original
   message (EIP-191 or EIP-712), and SignMessageLib marks a hash as signed. The policy can't see
   what was hashed, so a Safe message can be a dApp's Permit2 or order signature, valid through
   EIP-1271.
   - Mitigation: bound to the Safe and chain; `SAFE_SIGN_MESSAGES=false` refuses all of them.
3. **Off-chain `SafeTx` and `SafeOp` aren't simulated, and don't expire.** They're executed later,
   once the threshold is met, by whoever collects the signatures. A `SafeTx` has no deadline,
   only a nonce. The policy can't read chain state for typed data, so it can't check that
   `verifyingContract` is a Safe (rather than any contract with the same domain shape), that the
   signer owns it, or that the nonce is current.
   - Mitigation: the envelope rules (delegatecall, administration, refunds) apply statically; the
     transaction is simulated when an owner executes it, if the executor uses this service; a
     queued transaction is cancelled by executing another one with the same nonce.
4. **The Safe is identified by behaviour, not code hash.** The simulation shows a contract
   delegating to an official singleton, which is what a Safe proxy does. A contract that wraps a
   real singleton with extra code of its own would pass, and its extra effects are only bounded
   when the transaction is fully decoded (guarantee 6).
5. **Threshold and owners aren't checked against the Safe's state.** A threshold above the number
   of owners reverts on-chain (and in the simulation); in a `SafeTx` it isn't caught until
   execution.
6. **Owner and threshold changes are legitimate, and can also be the attack.** Adding an
   attacker as owner or lowering the threshold is exactly how a compromised UI would take a Safe.
   The policy signs them by default because Safe{Wallet} offers them.
   - Mitigation: `SAFE_OWNER_CHANGES=false`; every owner still signs the `SafeTx` themselves.
7. **4337 gas and paymasters.** A `SafeOp` sets gas limits and fees the Safe pays from its own
   balance; they aren't bounded. A configured paymaster may charge the Safe in tokens.
   - Mitigation: no paymaster unless configured.
8. **Token behavior and state drift.** As in the shared guarantees: the simulation shows the
   outcome at the latest block, and fee-on-transfer, rebasing or event-less tokens can make a
   decoded transfer look different (a fee-on-transfer token is refused by guarantee 6).
9. **Upgradeable contracts.** Safe singletons are immutable; modules, guards and fallback handlers
   configured by the operator, and any contract the Safe calls, are not.
10. **Flows refused on purpose.**
    - `approveHash` from an owner's wallet (Safe{Wallet}'s on-chain confirmation for wallets that
      can't sign typed data, and nested Safes): the approved hash can't be decoded. Confirm
      off-chain instead.
    - `eth_sign` (Safe{Wallet}'s fallback for some hardware wallets, and pre-v1.3.0 Safes): refused
      by the request parser. So are `SafeTx` without `chainId` (pre-v1.3.0 Safes).
    - Raw-hash `personal_sign` and the legacy proposer message (`<address><totp>`).
    - Recovery (Zodiac Delay modifier), custom modules, guards and fallback handlers, unless
      configured; `ExtensibleFallbackHandler` method and domain-verifier changes; `CreateCall`.
    - Nested Safes acting as owners (a parent Safe confirming a child Safe's transaction through
      `approveHash`): the parent's own transaction is signed as an opaque call to the child, but
      the child's transaction isn't decoded.
    - zkSync and chains outside the list (not on Safe's shared CREATE2 addresses).
