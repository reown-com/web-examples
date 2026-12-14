// Nimbus on a test domain as the relay sees it, for the verification and domain-change tests: what
// a connection from it gets, signed by a given key or unsigned.
import { expect, type BrowserContext } from "@playwright/test";

import { identity, openEmber, openNimbus, startConnect } from "./apps";
import { replaceSigner } from "./attacks";
import { appSignature, sha256 } from "./jwt";
import type { Key } from "./stack";

/** What a connection request from Nimbus on a domain gets. */
export type Outcome =
  /** Refused by the relay: the error Nimbus shows. */
  | { refused: string }
  /** Delivered: who Ember says sent it. */
  | { title: string; unsigned: boolean };

/**
 * Connects from Nimbus on `domain`, signed by `key` (any key, through a replaced signer) or
 * unsigned (`undefined`), and returns what happened. Closes the pages it opened.
 */
export async function connectFrom(
  context: BrowserContext,
  domain: string,
  key: Pick<Key, "privateJwk"> | undefined,
): Promise<Outcome> {
  const nimbus = await openNimbus(context, domain, key ? "on" : "off");
  try {
    if (key)
      await replaceSigner(nimbus, async (requestJson, _route, cnx) =>
        appSignature(key.privateJwk, {
          iss: domain,
          sub: sha256(requestJson),
          cnx,
        }),
      );
    const { uri, error } = await startConnect(nimbus);
    if (!uri) return { refused: error ?? "" };
    const ember = await openEmber(context, uri);
    try {
      await expect(ember.locator("#approve")).toBeVisible({ timeout: 30_000 });
      const { title, unsigned } = await identity(ember);
      return { title, unsigned };
    } finally {
      await ember.close();
    }
  } finally {
    await nimbus.close();
  }
}

/**
 * Waits until a connection from `domain` gets `expected`: the relay caches what the organization
 * service says for up to ~10 s, so a change there shows up a little later.
 */
export async function expectConnection(
  context: BrowserContext,
  domain: string,
  key: Pick<Key, "privateJwk"> | undefined,
  expected: Partial<{
    refused: string | RegExp;
    title: string;
    unsigned: boolean;
  }>,
) {
  let last: Outcome | undefined;
  await expect
    .poll(
      async () => {
        last = await connectFrom(context, domain, key);
        return Object.entries(expected).every(([k, v]) => {
          const got = (last as any)[k];
          return v instanceof RegExp
            ? typeof got === "string" && v.test(got)
            : got === v;
        });
      },
      {
        message: `a connection from ${domain} never got ${Object.entries(
          expected,
        )
          .map(([k, v]) => `${k} ${String(v)}`)
          .join(", ")}`,
        timeout: 45_000,
        intervals: [2_000],
      },
    )
    .toBe(true);
  return last!;
}
