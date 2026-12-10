# App Signature signer services (Rust, example)

Example backends that sign **Verify v4 App Signatures** for real apps, so a wallet can show the
app's verified domain on a request only when the app's own rules say the request is a legitimate
interaction with the app.

Each service holds one app's signing key in AWS KMS, exposes one endpoint the app's frontend
calls from the WalletConnect SDK's `appSignature` callback, decodes the request, simulates it, and
signs only what the app's policy allows. Anything it doesn't recognize is refused.

This is an **example**: production-shaped, but not audited and not deployed by WalletConnect.
Uniswap is the reference policy; other apps are added with
[CONTRIBUTING-APP.md](CONTRIBUTING-APP.md). What each policy guarantees, and what it can't, is in
[GUARANTEES.md](GUARANTEES.md), with a summary table of every app.

## Apps

Set `APP=<id>` to run a service for one app. Each policy lives in `src/apps/<id>/`, and its
guarantees in `guarantees/<id>.md`.

| Group | Apps (`APP=`) |
|---|---|
| Swaps | Uniswap (`uniswap`, reference), 1inch (`oneinch`), CoW Swap (`cow`), Curve (`curve`) |
| Lending and savings | Aave (`aave`), Compound III (`compound`), Morpho (`morpho`), Sky (`sky`), Spark (`spark`) |
| Smart accounts | Safe{Wallet} (`safe`) |
| Staking and restaking | Lido (`lido`), Rocket Pool (`rocketpool`), EigenLayer (`eigenlayer`), ether.fi (`etherfi`) |
| NFTs | OpenSea (`opensea`), Blur (`blur`) |
| Bridges and yield | Across (`across`), Stargate (`stargate`), Pendle (`pendle`) |

## The App Signature format

An App Signature is a compact JWS the app's backend signs for one WalletConnect message. The
frontend gets it from this service and the SDK sends it next to the message. The Relay verifies
it against the keys the app's domain published, then passes it to the wallet. The wallet SDK
checks `sub` against the message it decrypted and drops the message if they differ.

| Part | Value |
|---|---|
| Header | `{ "alg": "ES384", "typ": "JWT", "kid": "<RFC 7638 thumbprint of the signing key>" }`. `kid` is required. It must be the thumbprint of one of the domain's published keys, and only that key is tried. `ES256` is refused. The Relay and wallets also accept `ML-DSA-44`, but this example signs with ES384. |
| `iss` | The bare lowercase hostname the frontend runs on, e.g. `app.uniswap.org`. On a browser request the Relay requires the `Origin` host to be `iss`, and `iss` must be one of the project's organization's verified domains. |
| `sub` | base64url (no padding) of SHA-256 over the exact `requestJson` UTF-8 bytes: the plaintext JSON-RPC message (`wc_sessionRequest`, `wc_sessionCreate`, ...). It is the same on Sign v2 and Sign v3. There is no `cth` claim: the backend can't check a ciphertext hash, and the Relay ignores one. |
| `cnx` | Copied verbatim when the SDK passes one (Sign v3): the `connectionId`, or the proposal's `bindingPub`. It stops a signature from being replayed on another connection. |
| `exp` | Unix seconds, `now + 120`. The Relay refuses an `exp` more than 10 minutes ahead, or one that passed more than 60 s ago. Wallets never check it, and the SDK asks again when it retries a send. |

What the frontend passes: `appSignature.callback({ request, requestJson, cnx })` gives the
plaintext `requestJson` exactly as it will be sent. The frontend posts it to this service and
returns `{ appSignature }`.

How keys are published: the domain serves `https://<domain>/.well-known/wc-domain-verify.json`
as `{ "allowed_organizations": [...], "keys": [<public JWK>] }`. Each key is
`{ kty: "EC", crv: "P-384", x, y, kid, alg: "ES384", use: "sig" }`. The domain also publishes a
DNS TXT record at `_wc_domain_verify.<domain>`: `sha256=<base64url SHA-256 of the document's
bytes>`. WalletConnect's organization service holds a new key for 24 hours, with checks at random
times, before the Relay accepts it. `cargo run -- domain-document` prints both for the configured
key.

What the wallet sees: the Relay attaches `appMetadata { appSignature, statement }`. `statement`
is the organization service's own signed (ES384) identity statement for the domain, and lists
the domain's keys as `jwks`. The wallet builds the app's identity from the statement only. It
then checks the App Signature against the statement's `jwks` (strict `kid`) and checks `sub`.

Sources:
- Verify v4 design doc (Notion, "Verify v4"): "App Signatures", "Expiry (`exp`)", "What the
  wallet receives", "Signed identity statement" (the strict-`kid` rule was decided on 2026-12-08),
  "Post-quantum" (ES384, with ML-DSA-44 also accepted).
- [reown-com/rs-relay#2137](https://github.com/reown-com/rs-relay/pull/2137),
  `src/app_signature/mod.rs`: what the Relay verifies (`alg`, required `kid` = thumbprint, `iss`,
  `sub`, `cnx`, `exp`, `MAX_LIFETIME`, `CLOCK_SKEW`).
- [reown-com/web-examples#1058](https://github.com/reown-com/web-examples/pull/1058),
  `v3/dapp/src/pages/api/wc-attestation.ts` (the Nimbus reference backend: ES384,
  `{ iss, sub, cnx?, exp: now+120 }`, `typ: "JWT"`) and `v3/dapp/scripts/app-signature-keys.mjs`
  (P-384 keys, RFC 7638 `kid`, the `wc-domain-verify.json` shape).
- [WalletConnect/walletconnect-monorepo#7399](https://github.com/WalletConnect/walletconnect-monorepo/pull/7399)
  and [reown-com/yttrium#521](https://github.com/reown-com/yttrium/pull/521): the SDK callback
  (`requestJson` is the exact plaintext that `sub` hashes, on Sign v2 and v3), and the wallet's
  `sub` check.
- [reown-com/appkit#5855](https://github.com/reown-com/appkit/pull/5855): the `appSignature`
  option of `createAppKit`.

## The endpoint

`POST /v1/app-signature`, from the app's frontend:

```json
{ "requestJson": "{\"id\":1,\"jsonrpc\":\"2.0\",\"method\":\"wc_sessionRequest\",\"params\":{\"chainId\":\"eip155:1\",\"request\":{\"method\":\"eth_sendTransaction\",\"params\":[{\"from\":\"0x…\",\"to\":\"0x…\",\"data\":\"0x…\",\"value\":\"0x0\"}]}}}", "cnx": "…" }
```

`requestJson` is the exact request the wallet will see: the chain, and `from` / `to` / `data` /
`value`, or the EIP-712 typed data, or the `personal_sign` message. The service reads that
string and nothing else, so what it approves is what it signs.

- `200 { "appSignature": "<JWT>", "approved": { "kind", "summary", "simulation"? } }`
- `403 { "error": "refused", "code": "<stable code>", "reason": "…" }`: don't send the request. The
  callback should throw, so the SDK fails the send with `app_signature_failed`.
- `400` malformed, `413` too large, `429` rate limited. Every response carries `x-request-id`.

`GET /.well-known/wc-domain-verify.json` serves the public document. `GET /healthz` is a health
check.

Frontend wiring with AppKit:

```ts
createAppKit({
  // ...
  appSignature: {
    callback: async ({ requestJson, cnx }) => {
      const res = await fetch('https://signer.example.com/v1/app-signature', {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ requestJson, cnx })
      })
      const body = await res.json()
      if (!res.ok) throw new Error(`App Signature refused: ${body.code}`)
      return { appSignature: body.appSignature }
    }
  }
})
```

## How a request is decided

```
requestJson ─► parse (src/request.rs)
   ├─ JSON-RPC response, session housekeeping ─────────────────────────► sign
   ├─ connection (wc_sessionPropose / wc_sessionCreate / wc_sessionAuthenticate)
   │     SIGN_CONNECTIONS, One-Click Auth domain == iss, policy.connect ► sign
   └─ wc_sessionRequest
         chain allowlist ─► blocklist ─► policy.inspect (decode + shared filters)
            ├─ typed data / personal_sign: decided statically ─────────► sign / refuse
            └─ transactions: simulate (anvil fork or Tenderly) ─► blocklist
                 ─► policy.evaluate (flow checks) ─────────────────────► sign / refuse
```

## Layout

```
src/
  main.rs            service entrypoint; `domain-document` subcommand
  config.rs          environment variables (table in the module docs)
  server.rs          axum: CORS, Origin → iss, body limit, per-IP rate limit, request ids
  engine.rs          the decision pipeline
  request.rs         requestJson → normalized Request (transactions, typed data, personal_sign)
  policy.rs          the AppPolicy trait, Inspection, Expectations, Rejection codes
  jwt.rs             claims, header, thumbprint, domain document
  signer/            KeySigner: AWS KMS (ECC_NIST_P384, DER → r||s) and a local key
  simulate/          Simulator: anvil fork and Tenderly → asset changes, approvals, calls
  filters/           shared filters: chain/contract/selector/recipient/value/deadline,
                     approvals, EIP-712 (Permit2, EIP-2612), flows, cross-chain, blocklist
  chains.rs          Permit2 and wrapped native tokens per chain
  abi.rs             shared sol! bindings (ERC-20/721, WETH, Permit2)
  apps/mod.rs        the app registry (one line per app)
  apps/uniswap/      the reference policy
  apps/<id>/         every other app's policy (see Apps)
guarantees/<app>.md  per-app guarantees and the cases that can't be guaranteed
tests/               HTTP tests, fork tests, a live survey
```

## Running it

```sh
# Development: a local key, anvil forks (needs foundry's `anvil` on PATH).
export APP=uniswap APP_DOMAINS=localhost ALLOWED_ORIGINS=http://localhost:3000
export SIGNER=local APP_SIGNATURE_PRIVATE_JWK='<private P-384 JWK, from v3/dapp/scripts/app-signature-keys.mjs>'
export RPC_URL_1=https://… RPC_URL_8453=https://…
cargo run

# Production: KMS and Tenderly.
export SIGNER=kms AWS_KMS_KEY_ID=arn:aws:kms:…  # ECC_NIST_P384, SIGN_VERIFY
export SIMULATOR=tenderly TENDERLY_ACCOUNT=… TENDERLY_PROJECT=… TENDERLY_ACCESS_KEY=…
```

All configuration comes from environment variables (see `src/config.rs`). Nothing secret is in
the repository. `.env.example` lists every variable.

## Tests

```sh
cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
```

- Unit tests cover every shared filter, the JWT format, KMS signature conversion, the
  extraction of asset changes, the Tenderly response parser, and every app's decoders and
  flow checks (`src/apps/<id>/tests.rs`).
- `tests/server.rs` covers the HTTP service end to end: the JWT's header, claims and signature,
  refusals, CORS, origins, body limits and the rate limit.
- `tests/fork_<id>.rs` replays each app's real mainnet transactions on anvil forks. They need
  `RPC_URL_1` (an archive node, since they fork at past blocks) and skip without it. Run one app
  at a time: `RPC_URL_1=… cargo test --test fork_<id> -- --test-threads=1`.
- `tests/survey_uniswap.rs` (ignored by default) replays every Uniswap transaction in the latest
  blocks and prints each verdict. Use it to calibrate a policy against live traffic.

## Shared-code gaps found

Writing the 18 policies after Uniswap showed where the shared engine and filters fall short.
Each app works around these today, mostly by refusing; fixing them in shared code would let
policies sign more, or check more.

- **Policies can't read chain state in `inspect` or `evaluate`.** So they can't check Rocket
  Pool's deposit routing, a Safe's owners, threshold and nonce, or Sky's urns, and Pendle,
  Morpho and Curve validate markets and pools against snapshots taken when the policy was
  written or loaded.
- **anvil lacks EIP-4788 beacon block roots.** EigenPod proofs (`startCheckpoint`,
  `verifyWithdrawalCredentials`) revert in simulation, so they're refused.
- **The simulation exposes no logs.** Only asset changes, approvals and calls, so policies
  can't read protocol events (order ids, deposit ids, emitted amounts).
- **The blocklist doesn't look inside `MultiSend` or `SafeTx`.** Addresses nested in Safe
  batches and Safe transactions aren't checked against it.
- **`eth_sign` is refused by the parser.** Flows that still use it can't be signed.
- **`check_domain` requires `verifyingContract`.** EIP-712 domains without one, such as
  Across speed-ups, need their own check.
- **`flows::check` needs per-app relaxation for aggregator pools.** Pools named only inside an
  aggregator's route gain value, so each policy that routes through aggregators relaxes the
  third-party rule itself.
- **`chains::wrapped_native` covers 8 chains.** Apps on other chains list their own wrapped
  native token.
- **Helpers that belong in shared filters.** The NFT floor-price helper
  (`src/apps/opensea/pricing.rs`, also used by Blur) and the SIWE parser (OpenSea, Safe)
  should move to `src/filters/`.
