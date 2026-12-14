import { useEffect, useState } from 'react'
import Head from 'next/head'

import type { Account } from '@/components/Accounts'
import { appMetadataFrom, type Flags } from '@/components/AppIdentity'
import { PairSheet, type Proposal } from '@/components/PairSheet'
import { RequestSheet, type Request } from '@/components/RequestSheet'

/**
 * Every app-identity state Ember shows (Verify v4), with example data and no Relay: the screens
 * the Domain Verification Service docs describe. `/states` lists them; `/states?state=<name>`
 * opens one.
 */

const ICON = `data:image/svg+xml,${encodeURIComponent(
  '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><rect width="64" height="64" rx="14" fill="#3b6cf6"/><path d="M18 22h28v6H18zm0 10h20v6H18zm0 10h24v6H18z" fill="#fff"/></svg>'
)}`
const DOMAIN = 'app.example.com'
const ACCOUNT: Account = {
  id: 'example',
  label: 'Account 1',
  address: '0x5A0b54D5dc17e0AadC383d2db43B0a0D3E029c4c'
}

/** What the SDK hands a wallet: the app's metadata, and `verifyContext.verified`'s flags. */
interface Fixture {
  metadata: { name: string; url: string; icons: string[]; organizationName?: string }
  flags: Flags
}
const unverified = (flags: Flags = {}): Fixture => ({
  metadata: { name: '', url: '', icons: [] },
  flags
})
const BUSINESS_VERIFIED: Fixture = {
  metadata: {
    name: 'Example App',
    url: `https://${DOMAIN}`,
    icons: [ICON],
    organizationName: 'Example Inc.'
  },
  flags: { organizationName: 'Example Inc.' }
}

/**
 * Each state: what the SDK hands Ember, whether it's shown on a request (else a proposal), and
 * whether the wallet blocks a known scam instead of warning about it.
 */
const STATES: Record<
  string,
  { label: string; fixture: Fixture; request?: boolean; blockScams?: boolean }
> = {
  'business-verified': { label: 'Business verified', fixture: BUSINESS_VERIFIED },
  'domain-verified': {
    label: 'Domain verified',
    fixture: { metadata: { name: '', url: `https://${DOMAIN}`, icons: [] }, flags: {} }
  },
  unverified: {
    label: 'Unverified (unsigned, or signature dropped)',
    fixture: unverified()
  },
  scam: { label: 'Known scam', fixture: unverified({ isScam: true }) },
  blocked: {
    label: 'Known scam, blocked by the wallet',
    fixture: {
      metadata: { name: '', url: 'https://app.examp1e.com', icons: [] },
      flags: { isScam: true }
    },
    blockScams: true
  },
  'look-alike': { label: 'Look-alike', fixture: unverified({ isSimilarTo: DOMAIN }) },
  'signed-request': {
    label: 'Signed request, same identity',
    fixture: BUSINESS_VERIFIED,
    request: true
  }
}

const hex = (text: string) =>
  `0x${Array.from(new TextEncoder().encode(text), b => b.toString(16).padStart(2, '0')).join('')}`

function proposal({ metadata, flags }: Fixture, expiryTimestamp: number): Proposal {
  return {
    id: 1,
    params: {
      id: 1,
      expiryTimestamp,
      pairingTopic: '',
      relays: [{ protocol: 'irn' }],
      proposer: { publicKey: '', metadata: { description: '', ...metadata } },
      requiredNamespaces: {},
      optionalNamespaces: {
        eip155: {
          chains: ['eip155:1'],
          methods: ['personal_sign', 'eth_signTypedData_v4', 'eth_sendTransaction'],
          events: ['chainChanged', 'accountsChanged']
        }
      }
    },
    verifyContext: {
      verified: { origin: metadata.url, validation: metadata.url ? 'VALID' : 'UNKNOWN', ...flags }
    }
  } as unknown as Proposal
}

const request = ({ metadata, flags }: Fixture): Request => ({
  id: 1,
  topic: '',
  chainId: 'eip155:1',
  request: { method: 'personal_sign', params: [hex('Sign in to Example App'), ACCOUNT.address] },
  // As Ember reads a request: its session's peer metadata, and the request's verifyContext.
  appMetadata: appMetadataFrom(metadata, flags)
})

export default function States() {
  // Client only: the proposal's expiry is local time.
  const [state, setState] = useState<string | null>()
  useEffect(() => setState(new URLSearchParams(location.search).get('state')), [])
  if (state === undefined) return null
  const shown = state ? STATES[state] : undefined
  if (!shown)
    return (
      <main style={{ padding: 24 }}>
        <Head>
          <title>Ember · app identity states</title>
        </Head>
        <h2>App identity states</h2>
        <ul>
          {Object.entries(STATES).map(([name, { label }]) => (
            <li key={name}>
              <a href={`?state=${name}`}>{label}</a>
            </li>
          ))}
        </ul>
      </main>
    )
  const noop = () => {}
  return shown.request ? (
    <RequestSheet
      open
      request={request(shown.fixture)}
      pending={1}
      canSign={() => true}
      onAnswer={noop}
    />
  ) : (
    <PairSheet
      state={{
        phase: 'proposal',
        proposal: proposal(shown.fixture, Math.floor(Date.now() / 1000) + 300)
      }}
      account={ACCOUNT}
      blockScams={shown.blockScams}
      onPair={noop}
      onAnswer={noop}
      onAccounts={noop}
      onClose={noop}
    />
  )
}
