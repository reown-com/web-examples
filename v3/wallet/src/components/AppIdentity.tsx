import { AppIcon } from '@/components/ui'

/**
 * Who sent a proposal or request, as WalletConnect vouches for it (Verify v4), in the terms Ember
 * shows. The SDK puts the verified identity in the app's usual metadata (`name`, `url`, `icons`,
 * `organizationName`: empty without it, never what the app claimed) and the flags in
 * `verifyContext.verified` (`isScam`, `isSimilarTo`).
 */
export interface AppMetadata {
  domain?: string
  name?: string
  icon?: string
  /** The legal name of the app's organization as WalletConnect reviewed it: Business verified only. */
  organizationName?: string
  /** WalletConnect reviewed the business behind the app: Business verified. */
  isVerified: boolean
  /** WalletConnect flags the domain as a scam. */
  isScam: boolean
  /** The domain of a well-known verified app that this app's domain resembles. */
  isSimilarTo?: string
}

/** The app's metadata as the SDK hands it to a wallet. */
interface Metadata {
  name?: string
  url?: string
  icons?: string[]
  organizationName?: string
}
/** `verifyContext.verified`: the flags. */
export interface Flags {
  isScam?: boolean
  isSimilarTo?: string
  organizationName?: string
}

const hostOf = (url?: string) => {
  try {
    return url ? new URL(url).hostname : undefined
  } catch {
    return undefined
  }
}

/**
 * Reads the identity from the SDK's metadata and flags: the domain is `url`'s host (empty `url`:
 * unverified), and the app is Business verified once WalletConnect reviewed it (`name` set).
 */
export function appMetadataFrom(metadata?: Metadata, flags?: Flags): AppMetadata {
  const domain = hostOf(metadata?.url)
  const name = (domain && metadata?.name) || undefined
  const organizationName =
    (name && (metadata?.organizationName || flags?.organizationName)) || undefined
  return {
    ...(domain && { domain }),
    ...(name && { name }),
    ...(domain && metadata?.icons?.[0] && { icon: metadata.icons[0] }),
    ...(organizationName && { organizationName }),
    isVerified: !!name,
    isScam: flags?.isScam === true,
    ...(flags?.isSimilarTo && { isSimilarTo: flags.isSimilarTo })
  }
}

type WithVerifyContext = { verifyContext?: { verified?: Flags } }

/** A `session_proposal`'s app: `params.proposer.metadata` and `verifyContext`. */
export const appMetadataOfProposal = (
  p: WithVerifyContext & { params: { proposer: { metadata: Metadata } } }
) => appMetadataFrom(p.params.proposer.metadata, p.verifyContext?.verified)

/** A `session_request`'s app: its session's `peer.metadata`, and the request's `verifyContext`. */
export const appMetadataOfRequest = (
  r: WithVerifyContext,
  session?: { peer: { metadata: Metadata } }
) => appMetadataFrom(session?.peer.metadata, r.verifyContext?.verified)

const FLAGS = 'demo-wallet:session-flags'
const storedFlags = (): Record<string, Flags> => {
  try {
    return JSON.parse(localStorage.getItem(FLAGS) ?? '{}')
  } catch {
    return {}
  }
}
/**
 * A session keeps no `verifyContext`: Ember remembers its proposal's flags (`isScam`,
 * `isSimilarTo`) by session topic, to show them on the session.
 */
export function rememberFlags(topic: string, flags?: Flags) {
  if (!flags) return
  const { isScam, isSimilarTo } = flags
  localStorage.setItem(
    FLAGS,
    JSON.stringify({ ...storedFlags(), [topic]: { isScam, isSimilarTo } })
  )
}

/** A session's app: `peer.metadata`, and the flags its proposal had. */
export const appMetadataOfSession = (s: { topic: string; peer: { metadata: Metadata } }) =>
  appMetadataFrom(s.peer.metadata, storedFlags()[s.topic])

/** The states a wallet shows (on top of each, the Known scam and Look-alike warnings). */
export type AppState = 'Business verified' | 'Domain verified' | 'Unverified'

/**
 * Business verified: the domain, with the name and icon WalletConnect reviewed. Domain verified:
 * the domain only. Unverified: no domain, as the app's request was unsigned or WalletConnect
 * couldn't vouch for its signature.
 */
export const appState = (v: AppMetadata): AppState =>
  !v.domain ? 'Unverified' : v.isVerified ? 'Business verified' : 'Domain verified'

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
      <div style={{ textAlign: 'center' }}>
        <h3 style={{ margin: 0, display: 'inline' }}>{appLabel(v)}</h3>
        {v.organizationName && (
          <span id="app-business">
            {' '}
            · by <strong>{v.organizationName}</strong> ✓
          </span>
        )}
      </div>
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
