import { useEffect, useState } from 'react'
import Head from 'next/head'

import type { Account } from '@/components/Accounts'
import type { AppMetadata } from '@/components/AppIdentity'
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

const BUSINESS_VERIFIED: AppMetadata = {
  domain: DOMAIN,
  name: 'Example App',
  icon: ICON,
  isVerified: true,
  isScam: false
}

/**
 * Each state: what `appMetadata` holds, whether it's shown on a request (else a proposal), and
 * whether the wallet blocks a known scam instead of warning about it.
 */
const STATES: Record<
  string,
  { label: string; appMetadata: AppMetadata; request?: boolean; blockScams?: boolean }
> = {
  'business-verified': { label: 'Business verified', appMetadata: BUSINESS_VERIFIED },
  'domain-verified': {
    label: 'Domain verified',
    appMetadata: { domain: DOMAIN, isVerified: false, isScam: false }
  },
  unverified: {
    label: 'Unverified (unsigned, or signature dropped)',
    appMetadata: { isVerified: false, isScam: false }
  },
  scam: {
    label: 'Known scam',
    appMetadata: { isVerified: false, isScam: true }
  },
  blocked: {
    label: 'Known scam, blocked by the wallet',
    appMetadata: { domain: 'app.examp1e.com', isVerified: false, isScam: true },
    blockScams: true
  },
  'look-alike': {
    label: 'Look-alike',
    appMetadata: { isVerified: false, isScam: false, isSimilarTo: DOMAIN }
  },
  'signed-request': {
    label: 'Signed request, same identity',
    appMetadata: BUSINESS_VERIFIED,
    request: true
  }
}

const hex = (text: string) =>
  `0x${Array.from(new TextEncoder().encode(text), b => b.toString(16).padStart(2, '0')).join('')}`

function proposal(appMetadata: AppMetadata, expiryTimestamp: number): Proposal {
  return {
    id: 1,
    params: {
      id: 1,
      expiryTimestamp,
      pairingTopic: '',
      relays: [{ protocol: 'irn' }],
      proposer: { publicKey: '', metadata: { name: '', description: '', url: '', icons: [] } },
      requiredNamespaces: {},
      optionalNamespaces: {
        eip155: {
          chains: ['eip155:1'],
          methods: ['personal_sign', 'eth_signTypedData_v4', 'eth_sendTransaction'],
          events: ['chainChanged', 'accountsChanged']
        }
      }
    },
    appMetadata
  } as unknown as Proposal
}

const request = (appMetadata: AppMetadata): Request => ({
  id: 1,
  topic: '',
  chainId: 'eip155:1',
  request: { method: 'personal_sign', params: [hex('Sign in to Example App'), ACCOUNT.address] },
  appMetadata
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
      request={request(shown.appMetadata)}
      pending={1}
      canSign={() => true}
      onAnswer={noop}
    />
  ) : (
    <PairSheet
      state={{
        phase: 'proposal',
        proposal: proposal(shown.appMetadata, Math.floor(Date.now() / 1000) + 300)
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
