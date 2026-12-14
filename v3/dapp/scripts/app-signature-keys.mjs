#!/usr/bin/env node
// Makes an ES384 (P-384) key pair for Verify v4 App Signatures and prints what goes where:
//   node scripts/app-signature-keys.mjs [host] --org <verification id> [--org …]
//                                       [--project <verification id> …] [--out <file>]
// host defaults to localhost. The verification ID is your organisation's
// `wc_domain_verification_organization_…`, from the Dashboard's Domain verification page (the local
// stack's is its seed's domainVerificationId: rs-relay scripts/verify-v4-local/up.sh).
// 1. APP_SIGNATURE_PRIVATE_JWK, for the app's server (.env.local);
// 2. did.json, the host's did:web DID document, which it publishes at /.well-known/did.json, and
//    its TXT record at _did.<host>: `v=did1; did=did:web:<host>; h=<hash>`, h being the base58btc
//    sha2-256 multihash of the document's JCS form (RFC 8785). --out writes the document to a file;
// 3. RELAY_VERIFY_V4_DOMAINS, the Relay's static registry entry for the domain.
// The document follows the organization service's rules, as @walletconnect/app-signature's
// didDocument writes it: the key a JsonWebKey verification method named by its RFC 7638 thumbprint
// and listed in assertionMethod; 1-32 organisation IDs and optional project IDs in the
// WalletConnectVerify service.
import { createHash, webcrypto } from 'node:crypto'
import { writeFileSync } from 'node:fs'

const ORG_ID = /^wc_domain_verification_organization_[A-Za-z0-9_-]+$/
const ID = /^[\x21-\x7e]{1,128}$/

function usage(message) {
  console.error(`${message}

usage: node scripts/app-signature-keys.mjs [host] --org <verification id> [--org …]
                                          [--project <verification id> …] [--out <file>]`)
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
for (const p of projects) if (!ID.test(p)) usage(`"${p}" isn't a project's verification ID`)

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

const did = `did:web:${host}`
const method = `${did}#${kid}`
const doc = {
  '@context': ['https://www.w3.org/ns/did/v1'],
  id: did,
  verificationMethod: [
    {
      id: method,
      type: 'JsonWebKey',
      controller: did,
      publicKeyJwk: { kty, crv, x, y, alg: 'ES384', use: 'sig' }
    }
  ],
  assertionMethod: [method],
  service: [
    {
      id: `${did}#walletconnect`,
      type: 'WalletConnectVerify',
      serviceEndpoint: {
        allowed_organizations: [...new Set(orgs)],
        ...(projects.length ? { allowed_projects: [...new Set(projects)] } : {})
      }
    }
  ]
}
const document = `${JSON.stringify(doc, null, 2)}\n`

// RFC 8785 for what a did.json holds (strings, arrays, objects).
const jcs = v =>
  v === null || typeof v !== 'object'
    ? JSON.stringify(v)
    : Array.isArray(v)
      ? `[${v.map(jcs).join(',')}]`
      : `{${Object.keys(v)
          .sort()
          .map(k => `${JSON.stringify(k)}:${jcs(v[k])}`)
          .join(',')}}`
function base58btc(bytes) {
  const A = '123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz'
  let n = BigInt(`0x${bytes.toString('hex')}`)
  let s = ''
  while (n > 0n) {
    s = A[Number(n % 58n)] + s
    n /= 58n
  }
  let zeros = 0
  while (zeros < bytes.length && bytes[zeros] === 0) zeros++
  return `z${'1'.repeat(zeros)}${s}`
}
const h = base58btc(
  Buffer.concat([Buffer.from([0x12, 0x20]), createHash('sha256').update(jcs(doc)).digest()])
)
const txt = `v=did1; did=${did}; h=${h}`
if (out) writeFileSync(out, document)

// The Relay's static registry entry. `status: 'verified'` makes it an entry the Relay serves (its
// document checks out). Its verification status, as the Relay reports it to the organization
// service's validate format (`verify.domains[].status`, `verify.origin.status`), follows
// `requireSignatures`: false, Monitoring (signed requests show the domain, unsigned ones are
// delivered unverified); true, Domain Verified (App Signatures required, connection requests
// included, so `requireSignedConnections` is set with it).
const registry = [
  {
    domain: host,
    status: 'verified',
    keys: [{ kid, jwk: pub, validFrom: 0 }],
    requireSignatures: false,
    requireSignedConnections: false,
    blocked: false,
    tier: 'domain_verified',
    name: null,
    icon: null
  }
]

console.log(`# 1. App server, in v3/dapp/.env.local (keep it secret)
NEXT_PUBLIC_APP_SIGNATURE=on
NEXT_PUBLIC_APP_SIGNATURE_DOMAINS=${host}
APP_SIGNATURE_PRIVATE_JWK='${JSON.stringify(privJwk)}'

# 2. Public: https://${host}/.well-known/did.json${out ? ` (written to ${out})` : ''}
${document}
# and its TXT record. TTL: a longer one means a DNS takeover takes longer to reach wallets, but
# key rotations wait longer too. Start with 1 hour (3600); raise it toward 24 hours (86400) once
# your keys are stable; lower it a day before a planned rotation.
_did.${host}. 3600 IN TXT "${txt}"

# 3. Relay, its static Verify v4 registry: the domain Monitoring. For Domain Verified (App Signatures
# required, connection requests included), set requireSignatures and requireSignedConnections to true.
RELAY_VERIFY_V4_DOMAINS='${JSON.stringify(registry)}'`)
