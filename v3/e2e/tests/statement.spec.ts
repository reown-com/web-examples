// The wallet takes the app's identity only from WalletConnect's signed identity statement, never
// from the Relay's word: a Relay (or anything between it and Ember) that changes the identity in
// `appMetadata` gets Default ("Unverified app"), not the name it put there.
import { expect, test } from "@playwright/test";

import { identity, openNimbus, shot, startConnect } from "../lib/apps";
import {
  DOMAINS,
  EMBER_URL,
  RELAY_URL,
  setBusinessVerified,
  VERIFIED_NAME,
} from "../lib/stack";

const ALTERED = "Altered Bank";

/** `jws` with its claims' `name` replaced, not signed again. */
function renamed(jws: string, name: string): string {
  const [header, claims, signature] = jws.split(".");
  const decoded = JSON.parse(Buffer.from(claims, "base64url").toString());
  decoded.name = name;
  return [
    header,
    Buffer.from(JSON.stringify(decoded)).toString("base64url"),
    signature,
  ].join(".");
}

test.describe("the identity statement", () => {
  test.afterEach(() => setBusinessVerified(false));

  test("identity fields the Relay altered show Default, not the altered name", async ({
    context,
  }, testInfo) => {
    await setBusinessVerified(true);
    const nimbus = await openNimbus(context, DOMAINS.businessVerified, "on");
    const { uri, error } = await startConnect(nimbus);
    if (!uri) throw new Error(`Nimbus couldn't connect: ${error}`);

    // Ember's fetch of the connection request, as a Relay that lies about the app would answer
    // it: the name changed in the plain fields and inside the statement.
    let altered = false;
    await context.route(`${RELAY_URL}/v3/connections/*`, async (route) => {
      const request = route.request();
      if (
        request.method() !== "GET" ||
        !/\/v3\/connections\/[^/?]+(\?|$)/.test(request.url())
      ) {
        return route.continue();
      }
      const response = await route.fetch();
      const body = await response.json();
      const md = body.appMetadata;
      expect(md?.statement, "the Relay forwards a statement").toBeTruthy();
      md.name = ALTERED;
      md.statement = renamed(md.statement, ALTERED);
      altered = true;
      await route.fulfill({ response, json: body });
    });

    const ember = await context.newPage();
    await ember.goto(`${EMBER_URL}/#uri=${encodeURIComponent(uri)}`);
    await expect(ember.locator("#approve")).toBeVisible({ timeout: 30_000 });
    expect(altered, "Ember's fetch went through the altering route").toBe(true);

    const shown = await identity(ember);
    expect(shown).toEqual({
      title: "Unverified app",
      domain: undefined,
      verified: false,
      scam: false,
      unsigned: true,
    });
    await expect(
      ember.locator(".sheet #app-identity").last(),
    ).not.toContainText(ALTERED);
    await expect(
      ember.locator(".sheet #app-identity").last(),
    ).not.toContainText(VERIFIED_NAME);
    await shot(ember, testInfo, "statement-altered-default");
  });
});
