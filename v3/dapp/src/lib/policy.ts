// What Nimbus's signing backend (pages/api/wc-attestation.ts) agrees to sign. It signs what the app
// meant to do, not whatever its frontend asks: a compromised frontend can only ask for these.
// Built from @walletconnect/app-signature's allowlist policy and rules (lib/app-signature).
import { basicPolicy, evmTransactionRule, typedDataRule } from './app-signature'
import type { Session } from './session'
import { NIMBUS_CONTRACTS } from './common'

/** The wallet methods Nimbus asks for. */
export const ALLOWED_METHODS = ['personal_sign', 'eth_signTypedData_v4', 'eth_sendTransaction']

/**
 * - Connections: the Sign v2 proposal, the Sign v3 session create.
 * - Session messages: only pings, which carry no request. Sign v3 responses are signed too.
 * - personal_sign: any message.
 * - eth_signTypedData_v4: fields naming who gets value (to, spender, …) may only name the account
 *   itself or one of Nimbus's contracts.
 * - eth_sendTransaction: any call to Nimbus's own contracts; ETH, ERC-20 transfers and approvals
 *   only to the account itself or Nimbus's contracts; no other calldata, no deployments.
 */
export const policy = basicPolicy<Session>({
  sessionMethods: ['wc_sessionPing'],
  methods: {
    personal_sign: true,
    eth_signTypedData_v4: typedDataRule({ recipients: NIMBUS_CONTRACTS }),
    eth_sendTransaction: evmTransactionRule({ contracts: NIMBUS_CONTRACTS })
  }
})
