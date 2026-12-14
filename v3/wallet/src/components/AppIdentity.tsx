import { AppIcon } from '@/components/ui'

/**
 * Who sent a proposal or request, as the Relay vouches for it (Verify v4): the SDK's
 * `appMetadata`. Every field comes from the Relay, never from the app's own metadata. Newer than
 * the SDK's published types, so declared here.
 */
export interface AppMetadata {
  domain?: string
  name?: string
  icon?: string
  /** WalletConnect reviewed the business behind the app: Business verified. */
  isVerified: boolean
  /** WalletConnect flags the domain as a scam. */
  isScam: boolean
  /** The domain of a well-known verified app that this app's domain resembles. */
  isSimilarTo?: string
}

/** The states a wallet shows (on top of each, the Known scam and Look-alike warnings). */
export type AppState = 'Business verified' | 'Domain verified' | 'Unverified'

/**
 * Business verified: the domain, with the name and icon WalletConnect reviewed. Domain verified:
 * the domain only. Unverified: no domain, as the app's request was unsigned or WalletConnect
 * couldn't vouch for its signature.
 */
export const appState = (v: AppMetadata): AppState =>
  !v.domain ? 'Unverified' : v.isVerified ? 'Business verified' : 'Domain verified'

const UNVERIFIED: AppMetadata = { isVerified: false, isScam: false }

/** An event's or session's `appMetadata`. An SDK without Verify v4 has none: unverified. */
export const appMetadataOf = (from: unknown): AppMetadata =>
  (from as { appMetadata?: AppMetadata } | undefined)?.appMetadata ?? UNVERIFIED

/** What to call the app in one line: its reviewed name, else its domain. */
export const appLabel = (v: AppMetadata) => v.name || v.domain || 'Unverified app'

/**
 * Renders whatever `appMetadata` has: the domain if there is one, the name and icon if there
 * are, the state (Business verified, Domain verified or Unverified), and warnings for scams and
 * look-alikes, which apply on top of any state. Nothing else identifies the app.
 */
export function AppIdentity({
  appMetadata: v,
  size = 64
}: {
  appMetadata: AppMetadata
  size?: number
}) {
  const state = appState(v)
  return (
    <div
      className="stack"
      style={{ gap: 10, alignItems: 'center' }}
      id="app-identity"
      data-state={state}
    >
      {v.icon || v.name ? (
        <AppIcon src={v.icon} size={size} name={v.name || v.domain} />
      ) : (
        <span className="app-icon placeholder" style={{ width: size, height: size }}>
          {v.domain ? '🌐' : '?'}
        </span>
      )}
      <h3 style={{ margin: 0, textAlign: 'center' }}>{appLabel(v)}</h3>
      {v.name && v.domain && <span className="from">{v.domain}</span>}
      {state === 'Business verified' && (
        <span className="badge ok" id="verified-badge">
          ✓ Business verified
        </span>
      )}
      {state === 'Domain verified' && (
        <span className="badge neutral" id="domain-badge">
          Domain verified
        </span>
      )}
      {state === 'Unverified' && (
        <>
          <span className="badge neutral" id="unverified-badge">
            Unverified
          </span>
          <p className="muted" style={{ fontSize: 13, textAlign: 'center' }}>
            Nothing confirms who sent this: the app didn&apos;t sign it, or WalletConnect
            couldn&apos;t vouch for its signature.
          </p>
        </>
      )}
      {v.isScam && (
        <div className="callout warn" id="scam-warning">
          <strong>Known scam.</strong> WalletConnect flags this app as malicious.
        </div>
      )}
      {v.isSimilarTo && (
        <div className="callout amber" id="similar-warning">
          <strong>Look-alike.</strong> This app looks like <strong>{v.isSimilarTo}</strong>, but
          isn&apos;t it. Check the address.
        </div>
      )}
    </div>
  )
}
