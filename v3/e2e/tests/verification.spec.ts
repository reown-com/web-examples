// A domain's verification, through the organization API as the Dashboard calls it: enrolled, it is
// Monitoring (a signed request shows the domain, an unsigned one an unverified app, and both are
// delivered); "Require app signatures now" makes it Domain Verified, after which every unsigned
// request from its Origin is refused, connection requests included; turning verification off
// stops requiring them at once.
//
// The automatic path (Domain Verified once 90% of the past 24 hours' requests were signed, checked
// every 6 hours) needs time the local stack can't skip: the organization service's own tests cover
// it.
import { expect, test } from "@playwright/test";

import { connectFrom, expectConnection } from "../lib/domains";
import {
  domainRecord,
  enrol,
  freshDomain,
  keys,
  ORGANIZATION_ID,
  requireSignaturesNow,
  unpublishDocument,
  verificationOff,
} from "../lib/stack";

const REFUSED_UNSIGNED = "this domain requires App Signatures";

test.describe("verification", () => {
  test.setTimeout(240_000);

  test("Monitoring, then Domain Verified with Require app signatures now, then off again", async ({
    context,
  }, testInfo) => {
    const domain = freshDomain("verify");
    try {
      // 1. Enrolled: Monitoring, with the 14-day deadline and the signed share counted.
      const enrolled = await enrol(domain, [keys.app.publicJwk]);
      expect(enrolled).toMatchObject({
        status: "monitoring",
        requireSignatures: false,
        verifiedAt: null,
        onFile: true,
      });
      expect(
        Date.parse(enrolled.monitoringDeadline) -
          Date.parse(enrolled.monitoringSince),
      ).toBe(14 * 24 * 3600 * 1000);
      expect(enrolled.signedShare).toMatchObject({
        last24h: { signed: expect.any(Number), unsigned: expect.any(Number) },
        last1h: { signed: expect.any(Number), unsigned: expect.any(Number) },
      });
      expect(enrolled.keys).toEqual([
        expect.objectContaining({ kid: keys.app.kid, state: "active" }),
      ]);

      // While Monitoring, a signed request shows the domain, and an unsigned one is delivered as
      // an unverified app.
      await expectConnection(context, domain, keys.app, {
        title: domain,
        unsigned: false,
      });
      expect(await connectFrom(context, domain, undefined)).toEqual({
        title: "Unverified app",
        unsigned: true,
      });

      // 2. "Require app signatures now": Domain Verified at once, pressed by this organization.
      const pressed = await requireSignaturesNow(domain);
      expect(pressed.status, JSON.stringify(pressed.body)).toBe(200);
      expect(pressed.body).toMatchObject({
        status: "verified",
        requireSignatures: true,
        verifiedBy: ORGANIZATION_ID,
      });
      expect(pressed.body.verifiedAt).toBeTruthy();
      // Only while Monitoring.
      expect((await requireSignaturesNow(domain)).status).toBe(409);

      // Unsigned, Nimbus's connection request is refused (app_signature_required), at once.
      const refused = await expectConnection(context, domain, undefined, {
        refused: new RegExp(REFUSED_UNSIGNED),
      });
      testInfo.annotations.push({
        type: "refused",
        description: (refused as { refused: string }).refused,
      });
      // Signed, it still connects.
      expect(await connectFrom(context, domain, keys.app)).toEqual({
        title: domain,
        unsigned: false,
      });

      // 3. Verification off, at once: unsigned requests are delivered again.
      const off = await verificationOff(domain);
      expect(off.status, JSON.stringify(off.body)).toBe(200);
      expect(off.body.requireSignatures).toBe(false);
      expect(off.body.status).not.toBe("verified");
      await expectConnection(context, domain, undefined, {
        title: "Unverified app",
        unsigned: true,
      });
      expect((await domainRecord(domain)).requireSignatures).toBe(false);
    } finally {
      unpublishDocument(domain);
    }
  });
});
