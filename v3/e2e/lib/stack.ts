// The local Verify v4 stack (rs-relay's scripts/verify-v4-local) these tests run against: where it
// is, its keys, and the organization service's API and local development controls.
import { execFileSync } from "node:child_process";
import { createHash, randomBytes } from "node:crypto";
import {
  existsSync,
  mkdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));

/** rs-relay's scripts/verify-v4-local. Defaults to an rs-relay checkout next to web-examples. */
export const STACK_DIR = resolve(
  process.env.VERIFY_V4_LOCAL ??
    join(here, "../../../../rs-relay/scripts/verify-v4-local"),
);
const STATE = join(STACK_DIR, ".state");

function readEnv(file: string): Record<string, string> {
  if (!existsSync(file))
    throw new Error(
      `${file} not found: start the stack (rs-relay scripts/verify-v4-local/up.sh) and set VERIFY_V4_LOCAL to that directory`,
    );
  return Object.fromEntries(
    readFileSync(file, "utf8")
      .split("\n")
      .filter((l) => /^[A-Z_]+=/.test(l))
      .map((l) => [l.slice(0, l.indexOf("=")), l.slice(l.indexOf("=") + 1)]),
  );
}

export const stack = readEnv(join(STATE, "stack.env"));
export const RELAY_URL = stack.RELAY_URL;
export const PROJECT_ID = stack.PROJECT_ID;
export const ORGANIZATION_ID = stack.ORGANIZATION_ID;
export const DOMAIN_VERIFICATION_ID = stack.DOMAIN_VERIFICATION_ID;
/** The organization API as the WalletConnect Dashboard calls it (through the local gateway). */
export const ORGANIZATION_API = stack.ORGANIZATION_API_DASHBOARD;
/** The organization service itself, for its local development controls (`/local-dev/*`). */
export const ORGANIZATION_URL =
  process.env.ORGANIZATION_URL ?? "http://127.0.0.1:8400";

export const NIMBUS_PORT = Number(process.env.NIMBUS_PORT ?? 3000);
export const EMBER_URL = process.env.EMBER_URL ?? "http://localhost:3001";
export const DASHBOARD_URL =
  process.env.DASHBOARD_URL ?? "http://localhost:5173";
export const nimbusUrl = (host: string) => `http://${host}:${NIMBUS_PORT}`;

export interface Key {
  kid: string;
  privateJwk: JsonWebKey & { kid?: string };
  publicJwk: JsonWebKey & { kid?: string };
}
/** The stack's throwaway keys: `app` (published by app, required, scam and other.localhost),
 * `other` (other.localhost's own) and `wrong` (published by no domain). */
export const keys = JSON.parse(
  readFileSync(join(STATE, "keys.json"), "utf8"),
) as Record<"app" | "other" | "wrong", Key>;

/**
 * What the seeded domains are (up.sh). Each is enrolled (Monitoring) once its first refresh
 * passes; `required` is Domain Verified (global setup presses "Require app signatures now" if
 * up.sh didn't), so it requires App Signatures on everything from its Origin, connection requests
 * included.
 */
export const DOMAINS = {
  businessVerified: "app.localhost",
  domainVerified: "other.localhost",
  unknown: "unknown.localhost",
  scam: "scam.localhost",
  required: "required.localhost",
} as const;
export const VERIFIED_NAME = "Verify v4 E2E";

/** A fresh domain under `*.new.localhost`, which Nimbus can sign for (NEXT_PUBLIC_APP_SIGNATURE_DOMAINS). */
export const freshDomain = (label: string) =>
  `${label}-${Date.now().toString(36)}${Math.floor(Math.random() * 1e4)}.new.localhost`;

const wellKnown = (domain: string) =>
  join(STATE, "well-known", `${domain}.json`);
/** `*.localhost` has no DNS: the stack's domain server answers its `_did` TXT records from here. */
const txtRecords = (domain: string) => join(STATE, "txt", `${domain}.txt`);

// RFC 8785 (JCS) for what a did.json holds: strings, arrays, objects.
const jcs = (v: unknown): string =>
  v === null || typeof v !== "object"
    ? JSON.stringify(v)
    : Array.isArray(v)
      ? `[${v.map(jcs).join(",")}]`
      : `{${Object.keys(v)
          .sort()
          .map((k) => `${JSON.stringify(k)}:${jcs((v as any)[k])}`)
          .join(",")}}`;

function base58btc(bytes: Buffer): string {
  const alphabet = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";
  let n = BigInt(`0x${bytes.toString("hex")}`);
  let out = "";
  while (n > BigInt(0)) {
    out = alphabet[Number(n % BigInt(58))] + out;
    n /= BigInt(58);
  }
  let zeros = 0;
  while (zeros < bytes.length && bytes[zeros] === 0) zeros++;
  return `z${"1".repeat(zeros)}${out}`;
}

/**
 * The `_did.<domain>` TXT record that vouches for a did.json: `v=did1; did=<its id>; h=<hash>`,
 * h being the base58btc sha2-256 multihash of the document's JCS form.
 */
export const txtValue = (doc: { id: string }) => {
  const digest = createHash("sha256").update(jcs(doc)).digest();
  return `v=did1; did=${doc.id}; h=${base58btc(Buffer.concat([Buffer.from([0x12, 0x20]), digest]))}`;
};

/**
 * Publishes `domain`'s /.well-known/did.json (did:web), naming the stack's organization (or the
 * given domain verification IDs instead) in its WalletConnectVerify service, with each key a
 * JsonWebKey verification method named by its RFC 7638 thumbprint (its `kid`), and its `_did` TXT record with the
 * document's hash: the service needs both. `txt: false` leaves the TXT record as it was (a change
 * of the web host alone, which no longer matches it).
 */
export function publishDocument(
  domain: string,
  publicJwks: (JsonWebKey & { kid?: string })[],
  {
    organizations = [DOMAIN_VERIFICATION_ID],
    txt = true,
  }: { organizations?: string[]; txt?: boolean } = {},
) {
  const did = `did:web:${domain}`;
  const methods = publicJwks.map(({ kty, crv, x, y }) => ({
    // Always named by the key's RFC 7638 thumbprint: the kid signatures carry.
    id: `${did}#${createHash("sha256")
      .update(JSON.stringify({ crv, kty, x, y }))
      .digest("base64url")}`,
    type: "JsonWebKey",
    controller: did,
    publicKeyJwk: { kty, crv, x, y, alg: "ES384", use: "sig" },
  }));
  const doc = {
    "@context": ["https://www.w3.org/ns/did/v1"],
    id: did,
    verificationMethod: methods,
    assertionMethod: methods.map((m) => m.id),
    service: [
      {
        id: `${did}#walletconnect`,
        type: "WalletConnectVerify",
        serviceEndpoint: {
          allowed_organizations: organizations,
          allowed_projects: [PROJECT_ID],
        },
      },
    ],
  };
  writeFileSync(wellKnown(domain), `${JSON.stringify(doc, null, 2)}\n`);
  if (txt) {
    mkdirSync(dirname(txtRecords(domain)), { recursive: true });
    writeFileSync(txtRecords(domain), `${txtValue(doc)}\n`);
  }
  return doc;
}

/** Removes the did.json and its TXT record. */
export function unpublishDocument(domain: string) {
  rmSync(wellKnown(domain), { force: true });
  rmSync(txtRecords(domain), { force: true });
}

async function call(url: string, init: RequestInit = {}) {
  const res = await fetch(url, {
    ...init,
    headers: { "content-type": "application/json", ...(init.headers ?? {}) },
  });
  const text = await res.text();
  let body: any;
  try {
    body = JSON.parse(text);
  } catch {
    body = text;
  }
  return { status: res.status, body };
}

const domainsApi = `${ORGANIZATION_API}/v1/organizations/${ORGANIZATION_ID}/domains`;

/**
 * What the Dashboard's "Refresh domain verification" does, through the organization API. Refresh
 * is limited to one per domain per minute (429); by default this waits that out and refreshes
 * again, so a test can refresh a domain twice (`waitForLimit: false` returns the 429).
 */
export async function refreshDomain(
  domain: string,
  { waitForLimit = true }: { waitForLimit?: boolean } = {},
) {
  const deadline = Date.now() + 75_000;
  for (;;) {
    const r = await call(`${domainsApi}/${domain}/refresh`, { method: "POST" });
    if (r.status !== 429 || !waitForLimit || Date.now() > deadline) return r;
    await new Promise((resolve) => setTimeout(resolve, 5_000));
  }
}

/**
 * Refresh as another organization (one `createOrganization` made), through the same API the
 * Dashboard calls, waiting out the one-refresh-a-minute limit as `refreshDomain` does.
 */
export async function refreshDomainAs(organizationId: string, domain: string) {
  const deadline = Date.now() + 75_000;
  for (;;) {
    const r = await call(
      `${ORGANIZATION_API}/v1/organizations/${organizationId}/domains/${domain}/refresh`,
      { method: "POST" },
    );
    if (r.status !== 429 || Date.now() > deadline) return r;
    await new Promise((resolve) => setTimeout(resolve, 5_000));
  }
}

/**
 * Seeds another organization (a fresh key, name and project ID) with up.sh's `local_seed`, the
 * only way to create one locally: the service doesn't serve its create endpoints yet.
 */
export function createOrganization(name: string): {
  organizationId: string;
  domainVerificationId: string;
} {
  const seed = join(STATE, "target/pay-core/debug/examples/local_seed");
  const suffix = randomBytes(8).toString("hex");
  const out = execFileSync(
    seed,
    [`e2e-organization:${suffix}`, name, randomBytes(16).toString("hex")],
    {
      env: {
        ...process.env,
        ORGANIZATION_DYNAMODB_ENDPOINT:
          process.env.FLOCI_URL ?? "http://localhost:4566",
        ORGANIZATION_DYNAMODB_TABLE:
          process.env.ORGANIZATION_TABLE ?? "local-organization",
        AWS_ACCESS_KEY_ID: "test",
        AWS_SECRET_ACCESS_KEY: "test",
        AWS_REGION: "eu-central-1",
        // The AWS SDK loads native root certificates even for Floci's plain HTTP; without a
        // readable store it panics.
        SSL_CERT_FILE: process.env.SSL_CERT_FILE ?? "/etc/ssl/cert.pem",
      },
      encoding: "utf8",
    },
  );
  return JSON.parse(out.trim().split("\n").pop()!);
}

/** The organization's domains as the Dashboard sees them. */
export async function domainRecord(domain: string): Promise<any> {
  const { body } = await call(domainsApi);
  return (body?.domains ?? []).find((d: any) => d.domain === domain);
}

/** The organization API's answer: the HTTP status and the body (a DomainRecordResponse on 200). */
export type Answer = { status: number; body: any };

/** `POST …/domains/{domain}/<action>` as `organizationId` (the stack's organization by default). */
export function domainAction(
  domain: string,
  action: string,
  body?: unknown,
  organizationId: string = ORGANIZATION_ID,
): Promise<Answer> {
  return call(
    `${ORGANIZATION_API}/v1/organizations/${organizationId}/domains/${domain}/${action}`,
    {
      method: "POST",
      ...(body === undefined ? {} : { body: JSON.stringify(body) }),
    },
  );
}

/** "Require app signatures now": Monitoring → Domain Verified at once (409 when not monitoring). */
export const requireSignaturesNow = (domain: string, organizationId?: string) =>
  domainAction(domain, "require-signatures-now", undefined, organizationId);

/** Applies the domain's pending change at once (organizations on file before the change). */
export const approveChange = (
  domain: string,
  changeId: string,
  organizationId?: string,
) => domainAction(domain, "changes/approve", { changeId }, organizationId);

/** Rejects the pending change, once: the last approved file stays in force for 7 days. */
export const rejectChange = (
  domain: string,
  changeId: string,
  organizationId?: string,
) => domainAction(domain, "changes/reject", { changeId }, organizationId);

/** Turns verification off, always at once: App Signatures are no longer required. */
export const verificationOff = (domain: string, organizationId?: string) =>
  domainAction(domain, "verification/off", undefined, organizationId);

/** The last resort: blocks the domain's traffic for 24 hours. */
export const blockDomain = (domain: string, organizationId?: string) =>
  domainAction(domain, "block", undefined, organizationId);

/** Lifts a block at once. */
export const liftBlock = (domain: string, organizationId?: string) =>
  domainAction(domain, "block/lift", undefined, organizationId);

/**
 * Makes sure `domain` is Domain Verified: presses "Require app signatures now" if it's still
 * Monitoring. Throws if it isn't enrolled at all.
 */
export async function ensureVerified(domain: string) {
  const record = await domainRecord(domain);
  if (record?.status === "verified") return record;
  if (record?.status !== "monitoring")
    throw new Error(
      `${domain} isn't enrolled (${record?.status ?? "no record"}): run up.sh`,
    );
  const r = await requireSignaturesNow(domain);
  if (r.status !== 200)
    throw new Error(
      `require signatures now on ${domain}: ${r.status} ${JSON.stringify(r.body)}`,
    );
  return r.body;
}

/** Enrols a fresh domain: publishes its document with `publicJwks` and refreshes it (Monitoring). */
export async function enrol(
  domain: string,
  publicJwks: (JsonWebKey & { kid?: string })[],
) {
  publishDocument(domain, publicJwks);
  const r = await refreshDomain(domain);
  if (r.status !== 200 || r.body?.status !== "monitoring")
    throw new Error(`enrol ${domain}: ${r.status} ${JSON.stringify(r.body)}`);
  return r.body;
}

// The organization service's local development controls (pay-core services/organization
// src/local_dev.rs). They exist only with ORGANIZATION_LOCAL_DEV=true.

/** WalletConnect's scam data for a domain: either flag refuses its first Refresh (422 domain_flagged). */
export interface DomainFacts {
  isScam?: boolean;
  isSimilarTo?: string;
}

/** Stands in for WalletConnect's scam data: sets a domain's flags (`{}` clears them). */
export async function setFacts(domain: string, facts: DomainFacts) {
  const r = await call(
    `${ORGANIZATION_URL}/local-dev/domains/${domain}/facts`,
    {
      method: "PUT",
      body: JSON.stringify(facts),
    },
  );
  if (r.status !== 200)
    throw new Error(
      `set facts for ${domain}: ${r.status} ${JSON.stringify(r.body)}`,
    );
}

/** The business name the stack's organization review sets (the local review control needs one; wallets don't show it). */
export const VERIFIED_BUSINESS = "Verify v4 Local Inc.";
export const VERIFIED_ICON = "https://walletconnect.com/favicon.ico";

/**
 * Stands in for WalletConnect's review of the stack's organization (its business). Business
 * verified needs it `verified` and the project's review (`setProjectReview`). It covers every
 * domain the organization's keys sign for, so tests that expect the domain only turn it off.
 * Waits out the validate cache the relay keeps (up to ~10 s), so the next request sees it. Off by
 * default (global setup); a test that turns it on turns it off again in `afterEach`.
 */
let businessVerified = false;
export async function setBusinessVerified(
  verified: boolean,
  { force = false }: { force?: boolean } = {},
) {
  // Global setup turns it off; each worker remembers what it set since.
  if (!force && verified === businessVerified) return;
  businessVerified = verified;
  const r = await call(
    `${ORGANIZATION_URL}/local-dev/organizations/${ORGANIZATION_ID}/review`,
    {
      method: "PUT",
      body: JSON.stringify({ businessName: VERIFIED_BUSINESS, verified }),
    },
  );
  if (r.status !== 200)
    throw new Error(
      `set organization review: ${r.status} ${JSON.stringify(r.body)}`,
    );
  await new Promise((resolve) => setTimeout(resolve, 11_000));
}

/** Stands in for WalletConnect's review of the stack's project (its app): the name and icon shown. */
export async function setProjectReview(name: string, icon?: string) {
  const r = await call(
    `${ORGANIZATION_URL}/local-dev/projects/${PROJECT_ID}/review`,
    { method: "PUT", body: JSON.stringify({ name, icon }) },
  );
  if (r.status !== 200)
    throw new Error(
      `set project review: ${r.status} ${JSON.stringify(r.body)}`,
    );
}

/**
 * How long a detected change waits before it applies on its own (24 hours in production), through
 * the organization service's local development control `PUT /local-dev/change-delay`. Local
 * development defaults to 0: a detected change applies at once. Tests that look at a pending change
 * set one, and put it back to 0 (`LOCAL_CHANGE_DELAY`) when done.
 */
export async function setChangeDelay(seconds: number) {
  const r = await call(`${ORGANIZATION_URL}/local-dev/change-delay`, {
    method: "PUT",
    body: JSON.stringify({ seconds }),
  });
  if (r.status !== 200)
    throw new Error(`set change delay: ${r.status} ${JSON.stringify(r.body)}`);
}
/** Local development's default change delay: none. */
export const LOCAL_CHANGE_DELAY = 0;
/** A change delay long enough that a pending change stays pending for a whole test. */
export const PENDING_CHANGE_DELAY = 3_600;

/**
 * Re-checks one domain now (`POST /local-dev/domains/{domain}/recheck`): reads its document again
 * and, in local development, checks a Monitoring domain's signed share at once (every 6 hours in
 * production), so one with at least 90% of the past 24 hours' requests signed becomes Domain
 * Verified.
 */
export async function recheckDomain(domain: string) {
  const r = await call(
    `${ORGANIZATION_URL}/local-dev/domains/${domain}/recheck`,
    { method: "POST" },
  );
  if (r.status !== 204 && r.status !== 200)
    throw new Error(`recheck ${domain}: ${r.status} ${JSON.stringify(r.body)}`);
}
