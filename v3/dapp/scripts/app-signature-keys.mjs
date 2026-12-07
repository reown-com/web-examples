#!/usr/bin/env node
// Makes an ES384 (P-384) key pair for Verify v4 App Signatures and prints what goes where:
//   node scripts/app-signature-keys.mjs [host] --org <verification id> [--org …]
//                                       [--project <project id> …] [--out <file>]
// host defaults to localhost. The verification ID is your organisation's
// `wc_domain_verification_organization_…`, from the Dashboard's Domain verification page (the local
// stack's is its seed's domainVerificationId: rs-relay scripts/verify-v4-local/up.sh).
// 1. APP_SIGNATURE_PRIVATE_JWK, for the app's server (.env.local);
// 2. wc-domain-verify.json, which the domain publishes at /.well-known/wc-domain-verify.json, and
//    its TXT record at _wc_domain_verify.<host>: sha256= and the hash of the document's exact
//    bytes. --out writes the document to a file, so it's served byte for byte;
// 3. RELAY_VERIFY_V4_DOMAINS, the Relay's static registry entry for the domain.
// The document follows the organization service's rules, as @walletconnect/app-signature's
// wellKnownDocument writes it: 1-32 organisation IDs, optional project IDs, public keys only.
import { createHash, webcrypto } from 'node:crypto'
import { writeFileSync } from 'node:fs'

const ORG_ID = /^wc_domain_verification_organization_[A-Za-z0-9_-]+$/
const ID = /^[\x21-\x7e]{1,128}$/

function usage(message) {
  console.error(`${message}

usage: node scripts/app-signature-keys.mjs [host] --org <verification id> [--org …]
                                          [--project <project id> …] [--out <file>]`)
  process.exit(1)
}

const args = process.argv.slice(2)
const orgs = []
const projects = []
let host = 'localhost'
let out
for (let i = 0; i < args.length; i++) {
  const a = args[i]
  if (a === '--org' || a === '--project' || a === '--out') {
    const v = args[++i]
    if (v === undefined) usage(`${a} needs a value`)
    if (a === '--org') orgs.push(v)
    else if (a === '--project') projects.push(v)
    else out = v
  } else if (a.startsWith('--')) usage(`unknown option ${a}`)
  else host = a.toLowerCase()
}
if (orgs.length === 0)
  usage(
    "--org is required: the organization service refuses a document that allows no organisation. It's your organisation's verification ID, wc_domain_verification_organization_…"
  )
if (orgs.length > 32) usage('at most 32 organisations')
for (const o of orgs)
  if (!ORG_ID.test(o)) usage(`"${o}" isn't wc_domain_verification_organization_<id>`)
if (projects.length > 256) usage('at most 256 projects')
for (const p of projects) if (!ID.test(p)) usage(`"${p}" isn't a project ID`)

const { privateKey, publicKey } = await webcrypto.subtle.generateKey(
  { name: 'ECDSA', namedCurve: 'P-384' },
  true,
  ['sign', 'verify']
)
const priv = await webcrypto.subtle.exportKey('jwk', privateKey)
const { kty, crv, x, y } = await webcrypto.subtle.exportKey('jwk', publicKey)
// RFC 7638 thumbprint: the required members, in lexicographic order.
const kid = createHash('sha256').update(JSON.stringify({ crv, kty, x, y })).digest('base64url')
const pub = { kty, crv, x, y, kid, alg: 'ES384', use: 'sig' }
const privJwk = { kty, crv, x, y, kid, alg: 'ES384', use: 'sig', d: priv.d }

// Exactly what's served: the TXT record is the hash of these bytes.
const document = `${JSON.stringify(
  {
    allowed_organizations: [...new Set(orgs)],
    ...(projects.length ? { allowed_projects: [...new Set(projects)] } : {}),
    keys: [pub]
  },
  null,
  2
)}\n`
const txt = `sha256=${createHash('sha256').update(document).digest('base64url')}`
if (out) writeFileSync(out, document)

const registry = [
  {
    domain: host,
    status: 'verified',
    keys: [{ kid, jwk: pub, validFrom: 0 }],
    requireSignatures: false,
    tier: 'domain_verified',
    name: null,
    icon: null
  }
]

console.log(`# 1. App server, in v3/dapp/.env.local (keep it secret)
NEXT_PUBLIC_APP_SIGNATURE=on
NEXT_PUBLIC_APP_SIGNATURE_DOMAINS=${host}
APP_SIGNATURE_PRIVATE_JWK='${JSON.stringify(privJwk)}'

# 2. Public: https://${host}/.well-known/wc-domain-verify.json${out ? ` (written to ${out}; serve it byte for byte)` : ', byte for byte, with its final newline'}
${document}
# and the TXT record
_wc_domain_verify.${host}. TXT "${txt}"

# 3. Relay, its static Verify v4 registry
RELAY_VERIFY_V4_DOMAINS='${JSON.stringify(registry)}'`)
