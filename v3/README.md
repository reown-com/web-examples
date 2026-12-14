# Sign v3 examples

Two Next.js apps on the Sign v3 protocol:
- **Nimbus**, in `app/`, is the app.
- **Ember**, in `wallet/`, is the wallet.

Both use `@walletconnect/sign-client`'s `SignClient`, which speaks Sign v3 over the Sign v3 Rust SDK, with the WASM embedded, and falls back to Sign v2. They install the `2.26.1-canary-2` canary from npm; `scripts/use-local-sdk.sh` swaps in a local build.

```bash
cd v3/dapp && pnpm install && pnpm dev      # http://localhost:3000
cd v3/wallet && pnpm install && pnpm dev    # http://localhost:3001
```

## Try it

1. In Nimbus, click **Connect wallet**, then **Open Ember Wallet**. You can also paste the URI into Ember's **Connect dApp**.
2. In Ember, review the request and click **Connect**.
3. In Nimbus, use **Sign**, **Send ETH** or **Send USDC**, then approve in Ember.
   - Nimbus verifies signatures with viem.
   - Ember decodes ERC-20 transfers, and simulates transactions instead of broadcasting them.

The integration reads like a v2 app's:
- **dApp:** `client.connect()` then `approval()`, and `client.request()`.
- **Wallet:** `client.pair()`, then the `session_proposal` event, then `client.approve()`.
- **Events:** the familiar `client.on("session_request" | "session_delete" | …)`.

## Relay policy scenarios

The dev Relay screens connections and messages.

| Scenario | Set-up | What happens |
|---|---|---|
| Blocked project pair | Nimbus on **Policy project A** and Ember on **Policy project B**, using the project picker in each header | Ember's approval is refused: "Blocked by the Relay" |
| Sanctioned account | In Ember's account switcher, pick the account marked **sanctioned**, then connect | The connection succeeds. Requests naming the account are withheld, and Nimbus shows "No answer" after about 45 s |
| What text screening misses | Connect with a clean account. In Nimbus, send ETH or USDC with **Sanctioned address** as the recipient, or sign a message that mentions it | ETH straight to it is withheld. A USDC transfer to it, and a message naming it, both get through. Ember flags the address either way |

## Verify v4 App Signatures (experimental)

Nimbus can sign every request it sends, and Ember shows who sent it as the Relay vouches for it.

**Nimbus.** `src/pages/api/wc-attestation.ts` is a tiny signing backend. The SDK calls it before it creates a connection and before every message, through the `appSignature` callback in `src/lib/client.ts`.
- **Sign-in.** It signs nothing without a Nimbus session: an HttpOnly, SameSite=Strict cookie that **Sign in as demo user** sets (`src/pages/api/nimbus-session.ts`, no real auth). Signed out, Nimbus sends its connection request and requests unsigned, so Ember shows no app identity; signing a connection is optional for an app.
- **Policy: intent, not requests** (`src/lib/policy.ts`). It signs a connection, a ping, and only `personal_sign`, `eth_signTypedData_v4` and `eth_sendTransaction`. Value may go only to the connected account itself or to Nimbus's own contracts (`NEXT_PUBLIC_NIMBUS_CONTRACTS`, a demo vault by default), ERC-20 transfers and approvals included; any other call is refused. It reads the very `requestJson` string it hashes into `sub`, never a separately supplied object. Nimbus shows the refusal ("Not signed") and sends nothing.
- **The JWT.** ES384 (ECDSA P-384, SHA-384; ES256 is refused), with the key in `APP_SIGNATURE_PRIVATE_JWK`. The claims are `iss`, the host; `sub`, base64url SHA-256 of the request JSON exactly as the SDK sends it; `cnx`, on Sign v3, the connection the SDK names (the connectionId, or the proposal's bindingPub), copied verbatim, which the Relay requires so a signature can't be replayed on another connection; and `exp`, 2 minutes. `sub` always covers the plaintext, Sign v2 and sealed messages included, so the backend signs only a request it has read. No claim covers the encrypted bytes, which the backend couldn't check; the wallet's `sub` check binds the JWT to the content. A send retried after its JWT expired asks the backend again; wallets never check `exp`.

**Ember.** It shows who sent a proposal, request or session from what the SDK vouches for: the app's usual metadata, whose `name`, `url`, `icons` and `organizationName` WalletConnect sets (empty without it, never what the app claimed), and `verifyContext.verified`'s `isScam` and `isSimilarTo` (`params.proposer.metadata` and `verifyContext` on `session_proposal`; the session's `peer.metadata` and the request's `verifyContext` on `session_request`). A session keeps no `verifyContext`, so Ember remembers its proposal's flags. It renders:

- **Business verified** (`name` set): "<name> · by <organization's reviewed legal name> ✓", the reviewed icon, the domain, and a "✓ Business verified" badge;
- **Domain verified** (`url` set, `name` empty): the domain, when the app's signature checked out but WalletConnect hasn't reviewed the business;
- **Unverified** (`url` empty): "Unverified app", with no name or icon, when nothing vouches for the request;
- on top of any of them, a **Known scam** warning (`isScam`) and a **Look-alike** warning naming the domain it resembles (`isSimilarTo`: "This app looks like app.example.com, but isn't it. Check the address.").

An unsigned request, one whose signature the Relay dropped (a key still pending, a project the domain doesn't allow, a key the domain no longer lists), or one over Sign v2, shows as "Unverified app".

A wallet may block a known scam instead of warning about it: `PairSheet`'s `blockScams` shows "Request blocked" with only a Close button. Ember leaves it off and lets the user decide.

`/states` (`src/pages/states.tsx`) shows each of these screens, the blocked one included, with example data, no Relay needed: `http://localhost:3001/states`, or `/states?state=<name>` for one. A request whose signature is for another request never reaches Ember: the SDK drops it and answers Nimbus with an error.

**Signing on or off.** Nimbus's top bar has an **App Signatures: on/off** switch, remembered per host; `?appSignature=on` or `off` in the URL sets it too. It starts on for the hosts in `NEXT_PUBLIC_APP_SIGNATURE_DOMAINS`. It stands in for deploying the signing backend, or not: a domain sends unsigned until its backend is deployed, and a Domain Verified domain, which requires signatures, can be tried unsigned.

**Domain verification.** An organization enrols a domain in the WalletConnect Dashboard: the domain publishes its did.json and `_did` TXT record, and a **Refresh** checks them.
- **Monitoring.** Once the checks pass, the domain is Monitoring. A request with a valid App Signature shows the domain; an unsigned one is still delivered, as an unverified app.
- **Domain Verified.** Once at least 90% of the domain's requests over the past 24 hours are signed (checked every 6 hours), or as soon as someone presses **Require app signatures now**, the domain is Domain Verified, and App Signatures are required: the Relay refuses an unsigned request from its Origin, connection requests included, with `app_signature_required`. Turning verification off stops requiring them at once. A domain that doesn't get there within 14 days of Monitoring starting goes back to not verified.
- **Changes.** A change to the domain's keys, projects or organizations that a Refresh or the periodic re-check finds applies 24 hours after it was found. Until then a new key is Pending: its signatures are dropped, not refused, and the request is handled as unsigned (delivered as an unverified app while Monitoring). An organization already on file can approve the change at once, or reject it once (the last approved file then stays for 7 days).
- **Block.** As a last resort, an organization on file can block the domain's traffic for 24 hours (`domain_blocked`), and lift the block at once.

**A backend not to copy.** `src/pages/api/wc-attestation-insecure.ts` signs whatever any caller sends, with no policy. It answers only with `APP_SIGNATURE_INSECURE_DEMO=on`, for the exploit demo in `v3/e2e`: with it, an attacker's script gets the app's Business verified badge on its own transaction.

**For tests.** Nimbus puts its client on `window.nimbus.client`, so the end-to-end tests can send requests as a script injected into the page would.

Nimbus signs its Sign v2 traffic too (the fallback offer and requests on a v2 session). Wallets on older SDKs show it as unverified: the Relay sends them `attestation: ""` for every Sign v2 message and never mints a legacy attestation, since old SDKs can only bind one to the encrypted envelope, which the backend can't check.

**Run it against a Relay dev slot:**

1. Make a key pair for the host the app runs on:
   ```bash
   cd v3/dapp && node scripts/app-signature-keys.mjs localhost \
     --org wc_domain_verification_organization_… --out did.json
   ```
   `--org` is your organisation's verification ID, from the Dashboard's Domain verification page; the organization service refuses a document that allows none. `--project` (repeatable) limits the document to project verification IDs.
   It prints three things:
   - the app's env, for `v3/dapp/.env.local`;
   - `did.json`, the host's did:web DID document (the key as a `JsonWebKey` verification method in `assertionMethod`, the organisations and projects in a `WalletConnectVerify` service), for `https://<host>/.well-known/did.json`, and its TXT record at `_did.<host>`: `v=did1; did=did:web:<host>; h=<hash of the document's JCS form>`;
   - `RELAY_VERIFY_V4_DOMAINS`, the Relay's static registry entry, with the domain Monitoring (`requireSignatures` and `requireSignedConnections` both `true` make it Domain Verified).
2. Deploy the Relay's Verify v4 branch to a dev slot with that `RELAY_VERIFY_V4_DOMAINS`.
3. Point both apps at the slot: `NEXT_PUBLIC_RELAY_URL=https://pool-N.dev-relay.walletconnect.com` in each `.env.local`.
4. Install an `@walletconnect/sign-client` build with Verify v4 in both apps, then `pnpm dev`. The published `2.26.1-canary-2` predates it: Nimbus would send nothing signed, and Ember would show the name, URL and icon each app claims for itself, which nothing vouches for.
5. In Nimbus, click **Sign in as demo user**, connect, then send ETH to **Someone else** to see a refused signature.

## Configuration

All settings are optional. See `.env.local.example` in each app.
- **`NEXT_PUBLIC_RELAY_URL`:** a Relay that speaks Sign v3. Defaults to the dev Relay, `https://pool-1.dev-relay.walletconnect.com`; production doesn't speak v3 yet.
- **`NEXT_PUBLIC_PROJECT_ID`:** the default project, `sign-v3-demo`.
- **`NEXT_PUBLIC_WALLET_URL`:** dApp only, where "Open Ember Wallet" points. Defaults to `http://localhost:3001`.
- **`NEXT_PUBLIC_VERIFY_STATEMENT_KEYS`:** both apps, JSON `{ "<kid>": <P-384 JWK> }`: the Verify v4 identity statement keys the SDK trusts (`verifyStatementKeys`), instead of its built-in list. Wallets show an app's identity only from a statement signed by one of them; locally, the stack's organization service key.
- **`NEXT_PUBLIC_APP_SIGNATURE`:** app only, `on` to sign with the backend, which then needs `APP_SIGNATURE_PRIVATE_JWK`. It signs as the host the page is on (`iss`), and only on the hosts in `NEXT_PUBLIC_APP_SIGNATURE_DOMAINS` (comma-separated, `*.example.com` for any name under it), the ones whose published keys include this key; on any other host it sends unsigned. Empty, it signs on every host.
- **`NEXT_PUBLIC_NIMBUS_CONTRACTS`:** app only, comma-separated: Nimbus's own contracts, which the backend lets value go to besides the account itself.
- **`NIMBUS_SESSION_SECRET`:** app only, the key for the sign-in cookie. Defaults to one derived from `APP_SIGNATURE_PRIVATE_JWK`.
- **`APP_SIGNATURE_INSECURE_DEMO`:** app only, never in a deployment. `on` serves the insecure demo backend, `/api/wc-attestation-insecure`.

## Deploying to Vercel

Make one Vercel project per app, with **Root Directory** set to `v3/dapp` or `v3/wallet`. The framework is detected as Next.js. On the dApp, set `NEXT_PUBLIC_WALLET_URL` to the wallet's URL.

## Using a local SDK build

`scripts/use-local-sdk.sh` builds `@walletconnect/types`, `utils`, `core` and `sign-client` in a walletconnect-monorepo checkout, packs them to `v3/.local-sdk`, and installs them into both apps. It leaves `package.json` and `pnpm-lock.yaml` alone: a pnpmfile points every dependency on those four packages at the tarballs, and pnpm runs without a lockfile. The Sign v3 WASM is already embedded in sign-client's source, so it needs no Rust; the monorepo's `scripts/sync-v3-wasm.sh` rebuilds it.

```bash
MONOREPO_DIR=../walletconnect-monorepo v3/scripts/use-local-sdk.sh   # the default MONOREPO_DIR
SKIP_BUILD=1 v3/scripts/use-local-sdk.sh                              # pack what's already built
v3/scripts/use-local-sdk.sh --undo                                    # back to the lockfile's packages
```

Run it again after changing the SDK, then restart `pnpm dev`. A plain `pnpm install` in an app puts the published packages back.

### Against a local Relay

With rs-relay's `scripts/verify-v4-local/up.sh` running, the Relay is `http://127.0.0.1:8080`, it knows one project, and the `*.localhost` domains publish the keys in its `.state/keys.json`. Browsers resolve `*.localhost` to this machine, so Nimbus can run as any of them; `iss` must be the host it's opened at.

```bash
# v3/dapp/.env.local
NEXT_PUBLIC_RELAY_URL=http://127.0.0.1:8080
NEXT_PUBLIC_PROJECT_ID=c0ffee254729296a45a3885639ac7e10
NEXT_PUBLIC_APP_SIGNATURE=on
NEXT_PUBLIC_APP_SIGNATURE_DOMAINS=app.localhost,required.localhost,scam.localhost,other.localhost,*.new.localhost   # the domains publishing the app key
NEXT_PUBLIC_VERIFY_STATEMENT_KEYS=<rs-relay scripts/verify-v4-local/.state/statement-keys.json>   # both apps: the local identity statement key the SDK trusts
APP_SIGNATURE_PRIVATE_JWK='…'   # jq -c .app.privateJwk <rs-relay>/scripts/verify-v4-local/.state/keys.json
APP_SIGNATURE_INSECURE_DEMO=on   # local only: the insecure backend the exploit demo uses

# v3/wallet/.env.local
NEXT_PUBLIC_RELAY_URL=http://127.0.0.1:8080
NEXT_PUBLIC_PROJECT_ID=c0ffee254729296a45a3885639ac7e10
```

Open Ember at `http://localhost:3001` and Nimbus at any of these, with no restart in between:

- `http://app.localhost:3000`: signed, Ember shows "Business verified";
- `http://other.localhost:3000`: signed, Ember shows the domain only;
- `http://scam.localhost:3000`: signed, Ember shows the "Known scam" warning;
- `http://unknown.localhost:3000`: not in the list, so unsigned, and Ember shows "Unverified app";
- `http://required.localhost:3000`: signed; switch App Signatures off and Nimbus's connection is refused, since the domain is Domain Verified and requires signatures;
- `http://<anything>.new.localhost:3000`: a new domain, for walking it up from unverified to Monitoring, Domain Verified and Business verified.

### End-to-end tests

`v3/e2e` is a Playwright suite that drives Nimbus and Ember in a headless browser against the local stack: each status Ember shows, the upgrade from an unknown domain to Business verified (through the WalletConnect Dashboard), a domain's verification and changes, attacks that fail and attacks that succeed. Start the stack and both apps first, with the `.env.local` above.

```bash
cd v3/e2e && pnpm install && pnpm exec playwright install chromium
VERIFY_V4_LOCAL=<rs-relay>/scripts/verify-v4-local pnpm test
```

- `VERIFY_V4_LOCAL`: rs-relay's `scripts/verify-v4-local`, for its keys and the organization's IDs. Defaults to an rs-relay checkout next to this one. rs-relay's `scripts/verify-v4-local/browser.sh` runs the suite with it set.
- `DASHBOARD_PASSWORD` (and `DASHBOARD_EMAIL`, default `agent@walletconnect.invalid`): the local Dashboard's sign-in, for the upgrade test's Dashboard steps. Without it, that test refreshes the domain through the organization API instead, as the Dashboard does.
- `SCREENSHOTS=1` saves every screenshot to `v3/e2e/screenshots/`; they're in the HTML report (`pnpm exec playwright show-report`) either way.

| File | Covers |
|---|---|
| `tests/statuses.spec.ts` | Business verified, the domain only, Default (unverified), Security risk, and the refusal of an unsigned connection on a Domain Verified domain |
| `tests/upgrade.spec.ts` | A new domain: unverified, then its domain file and a Dashboard refresh (Monitoring: Ember shows the domain), then WalletConnect's review (Business verified), then a scam flag |
| `tests/verification.spec.ts` | Monitoring (signed shows the domain, unsigned is delivered unverified), **Require app signatures now** (Domain Verified: unsigned refused, connection requests included), turning verification off, and becoming Domain Verified on its own once the domain's requests are at least 90% signed (it waits for the Relay's 60 s count flush) |
| `tests/domain-changes.spec.ts` | A key rotation as a pending change (the new key's signatures dropped until it's approved), rejecting a change, and a 24-hour block and its lift |
| `tests/exploits-fail.spec.ts` | An unpublished key, a `sub` over another request (refused by the Relay on Sign v3, dropped by the wallet on Sign v2), another domain's token from another Origin, an expired token, unsigned or garbage-signed Sign v2 from a Domain Verified domain, a short domain hijack (its key only ever pending), old wallets, and the real backend's policy |
| `tests/statement.spec.ts` | Identity fields the Relay altered in `appMetadata` (the name, inside WalletConnect's signed identity statement too): Ember shows Default, not the altered name |
| `tests/exploits-succeed.spec.ts` | Where the protection ends: a backend that signs anything, a compromised frontend, unsigned Sign v2 with no Origin from a script, and a hijack nobody acts on for the whole 24-hour wait (shortened with the organization service's local `change-delay` control) |

## License

The vendored client in each app's `src/lib/sign-client-v3` is a build of `@walletconnect/sign-client/v3`, which is under the WalletConnect Community License: see the `LICENSE.md` and `NOTICE.md` next to it. Portions © 2025 Reown, Inc. All Rights Reserved.

## Notes

- **Storage.** Each app keeps its keys in `localStorage`, with one identity per project. The Relay keeps the project a client first registered with, so a switched identity would still count as its first one. **Reset** forgets an app's identities and sessions.
- **Keys.** Ember keeps one private key in `localStorage` under `demo-wallet-key`.
  - Account 2 is derived from it: `keccak256(key ‖ "ember/account/2")`.
  - If neither account is the sanctioned address, Ember adds it as a watch-only account.
- **Requests after a reload.** A request that arrived before Ember was reloaded drops off its list.
