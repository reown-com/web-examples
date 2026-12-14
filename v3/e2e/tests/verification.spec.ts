// A domain's verification, through the organization API as the Dashboard calls it: enrolled, it is
// Monitoring (a signed request shows the domain, an unsigned one an unverified app, and both are
// delivered); "Require app signatures now" makes it Domain Verified, after which every unsigned
// request from its Origin is refused, connection requests included; turning verification off
// stops requiring them at once.
//
// The automatic path: Domain Verified once at least 90% of the past 24 hours' requests were signed.
// Production checks every 6 hours; local development checks at every re-check of the domain, which
// the tests trigger. The relay sends its counts every 60 s, so that test waits up to ~2 minutes.
// The 14-day reset needs time the local stack can't skip: the organization service's own tests
// cover it.
import { expect, test } from "@playwright/test";

import { connectFrom, expectConnection } from "../lib/domains";
import {
  domainRecord,
  enrol,
  freshDomain,
  keys,
  ORGANIZATION_ID,
  recheckDomain,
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

  test("automatically Domain Verified once at least 90% of the domain's requests are signed", async ({
    context,
  }, testInfo) => {
    const domain = freshDomain("auto");
    try {
      await enrol(domain, [keys.app.publicJwk]);
      // No requests yet: no share, so it stays Monitoring.
      await recheckDomain(domain);
      expect((await domainRecord(domain)).status).toBe("monitoring");

      // Only signed requests from the domain (each connection request counts).
      await expectConnection(context, domain, keys.app, {
        title: domain,
        unsigned: false,
      });
      for (let i = 0; i < 2; i++)
        expect(await connectFrom(context, domain, keys.app)).toEqual({
          title: domain,
          unsigned: false,
        });

      // Once the relay has sent its counts (every 60 s), the next re-check finds 100% signed.
      let record: any;
      await expect
        .poll(
          async () => {
            await recheckDomain(domain);
            record = await domainRecord(domain);
            return record.status;
          },
          {
            message: "the domain never became Domain Verified on its own",
            timeout: 150_000,
            intervals: [5_000],
          },
        )
        .toBe("verified");
      expect(record).toMatchObject({
        requireSignatures: true,
        // Nobody pressed the button.
        verifiedBy: null,
      });
      expect(record.signedShare.last24h.signed).toBeGreaterThanOrEqual(3);
      expect(record.signedShare.last24h.unsigned).toBe(0);
      testInfo.annotations.push({
        type: "signed share",
        description: JSON.stringify(record.signedShare),
      });

      // Now unsigned requests from the domain are refused.
      await expectConnection(context, domain, undefined, {
        refused: new RegExp(REFUSED_UNSIGNED),
      });
    } finally {
      unpublishDocument(domain);
    }
  });
});
