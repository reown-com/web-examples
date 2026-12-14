// A copy of @walletconnect/app-signature, the server-side App Signature helper, from
// walletconnect-monorepo packages/app-signature (branch chris13524/verify-v4-app-signature-helper,
// ee8081e22). It isn't on npm yet, and Nimbus deploys on its own (Vercel), so it can't link to the
// monorepo: the files here are that package's src/ with `.js` dropped from relative imports.
// Don't edit them here: change the package and copy again. Once it's published, depend on it and
// delete this folder. Server only (node:crypto).
export {
  createAppSigner,
  handleSignRequest,
  AppSignatureRefusedError,
  DEFAULT_LIFETIME_S,
  DEFAULT_MAX_REQUEST_BYTES,
  MAX_SIGNER_LIFETIME_S,
} from "./signer";
export type {
  AppSigner,
  AppSignerOptions,
  AppSignatureKey,
  AppSignatureRefusalCode,
  SignInput,
  SignResult,
  SignResponse,
} from "./signer";
export {
  basicPolicy,
  evmTransactionRule,
  typedDataRule,
  personalSignRule,
  DEFAULT_SESSION_METHODS,
  SIGN_V2_CONNECT_METHODS,
  SIGN_V3_CONNECT_METHOD,
  ERC20_APPROVE,
  ERC20_TRANSFER,
  TYPED_DATA_RECIPIENT_FIELDS,
} from "./policy";
export type {
  BasicPolicyOptions,
  EvmTransactionRuleOptions,
  MessageKind,
  MethodRule,
  Policy,
  SigningContext,
  TypedDataRuleOptions,
} from "./policy";
export {
  generateAppSignatureKey,
  jwkThumbprint,
  publicJwkOf,
  toPrivateKey,
  isP384PublicJwk,
  didDocument,
  didDocumentHash,
  didDocumentKeys,
  didJsonUrl,
  didWeb,
  canonicalJson,
  base58btc,
  txtRecordName,
  txtRecordValue,
  ORGANIZATION_ID_PREFIX,
  DID_JSON_PATH,
  TXT_LABEL,
  SERVICE_TYPE,
  MAX_DOCUMENT_KEYS,
  MAX_DOCUMENT_ORGANIZATIONS,
  MAX_DOCUMENT_PROJECTS,
} from "./keys";
export type {
  AppSignaturePrivateJwk,
  AppSignaturePublicJwk,
  GeneratedAppSignatureKey,
  DidDocument,
  DidDocumentInput,
  DidDocumentOptions,
} from "./keys";
export {
  signJwt,
  verifyAppSignature,
  derToJose,
  joseSignature,
  keySigner,
  CLOCK_SKEW_S,
  MAX_JWT_LENGTH,
  MAX_LIFETIME_S,
} from "./jwt";
export type {
  AppSignatureClaims,
  Es384Signer,
  InvalidAppSignatureReason,
  VerificationKey,
  VerifyAppSignatureOptions,
  VerifyAppSignatureResult,
} from "./jwt";
export { hashPlaintext } from "./encoding";
