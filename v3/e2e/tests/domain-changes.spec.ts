// Changes on a verified domain, through the organization API as the Dashboard calls it. Any change
// to the domain's keys, projects or organizations that a Refresh (or the periodic re-check) detects
// is a pending change: it applies on its own 24 hours after it was detected. Until then a new key
// is Pending, and its signatures are dropped, not refused: the request is handled as unsigned
// (on these Monitoring domains, delivered as an unverified app). An
// organization on file before the change can approve it at once, or reject it once (the last
// approved file then stays for 7 days). As a last resort, an organization on file can block the
// domain's traffic for 24 hours, and lift the block at once.
//
// Local development applies a detected change at once unless the change-delay control sets a wait,
// which these tests do. Each test refreshes its domain more than once, so it waits out the
// one-refresh-a-minute limit.
import { expect, test } from "@playwright/test";

import { connectFrom, expectConnection } from "../lib/domains";
import {
  approveChange,
  blockDomain,
  createOrganization,
  domainRecord,
  enrol,
  freshDomain,
  keys,
  liftBlock,
  ORGANIZATION_ID,
  publishDocument,
  refreshDomain,
  rejectChange,
  LOCAL_CHANGE_DELAY,
  PENDING_CHANGE_DELAY,
  setChangeDelay,
  unpublishDocument,
} from "../lib/stack";

const DAY = 24 * 3600 * 1000;

/**
 * Enrols `domain` with the app key, then publishes the app key and `other` and refreshes: a pending
 * change adding `other`. Returns the record.
 */
async function rotate(domain: string) {
  await enrol(domain, [keys.app.publicJwk]);
  publishDocument(domain, [keys.app.publicJwk, keys.other.publicJwk]);
  const r = await refreshDomain(domain);
  expect(r.status, JSON.stringify(r.body)).toBe(200);
  return r.body;
}

test.describe("changes on a domain", () => {
  test.setTimeout(300_000);
  // Local development applies a detected change at once; these tests need it to wait, as the
  // 24 hours do in production.
  test.beforeEach(() => setChangeDelay(PENDING_CHANGE_DELAY));
  test.afterEach(() => setChangeDelay(LOCAL_CHANGE_DELAY));

  test("key rotation: the new key is a pending change, dropped until approved, then signs", async ({
    context,
  }) => {
    const domain = freshDomain("rotate");
    try {
      const record = await rotate(domain);
      const change = record.pendingChange;
      expect(change, JSON.stringify(record)).toMatchObject({
        added: { keys: [expect.objectContaining({ kid: keys.other.kid })] },
        removed: { keys: [] },
        failure: null,
        rejected: null,
        detectedBy: ORGANIZATION_ID,
        canApprove: true,
        canReject: true,
      });
      // 24 hours in production; here the delay set for the test.
      expect(Date.parse(change.appliesAt) - Date.parse(change.detectedAt)).toBe(
        PENDING_CHANGE_DELAY * 1000,
      );
      expect(record.keys.map((k: any) => [k.kid, k.state]).sort()).toEqual(
        [
          [keys.app.kid, "active"],
          [keys.other.kid, "pending"],
        ].sort(),
      );

      // A Pending key's signature is dropped, and the request delivered unsigned.
      expect(await connectFrom(context, domain, keys.other)).toEqual({
        title: "Unverified app",
        unsigned: true,
      });

      // Approving needs the change's current ID.
      expect(
        (await approveChange(domain, `${change.changeId}-stale`)).status,
      ).toBe(409);
      const approved = await approveChange(domain, change.changeId);
      expect(approved.status, JSON.stringify(approved.body)).toBe(200);
      expect(approved.body.pendingChange).toBeNull();
      expect(
        approved.body.keys.find((k: any) => k.kid === keys.other.kid)?.state,
      ).toBe("active");
      // Nothing left to approve.
      expect((await approveChange(domain, change.changeId)).status).toBe(404);

      // The new key signs as the domain once the relay's cache catches up.
      await expectConnection(context, domain, keys.other, {
        title: domain,
        unsigned: false,
      });
    } finally {
      unpublishDocument(domain);
    }
  });

  test("reject: the pending change waits 7 days instead, and can't be rejected again", async ({
    context,
  }) => {
    const domain = freshDomain("reject");
    try {
      const change = (await rotate(domain)).pendingChange;
      const rejected = await rejectChange(domain, change.changeId);
      expect(rejected.status, JSON.stringify(rejected.body)).toBe(200);
      const after = rejected.body.pendingChange;
      expect(after.rejected).toMatchObject({ by: ORGANIZATION_ID });
      expect(Date.parse(after.appliesAt) - Date.parse(after.rejected.at)).toBe(
        7 * DAY,
      );
      expect(after.canReject).toBe(false);
      // Once only.
      expect((await rejectChange(domain, after.changeId)).status).toBe(409);
      // The key is still not on file: its signature is dropped.
      expect(
        rejected.body.keys.find((k: any) => k.kid === keys.other.kid)?.state,
      ).toBe("pending");
      expect(await connectFrom(context, domain, keys.other)).toEqual({
        title: "Unverified app",
        unsigned: true,
      });
    } finally {
      unpublishDocument(domain);
    }
  });

  test("block: the domain's traffic is refused for 24 hours, until an organization on file lifts it", async ({
    context,
  }) => {
    const domain = freshDomain("block");
    const stranger = createOrganization("E2E stranger");
    try {
      await enrol(domain, [keys.app.publicJwk]);
      // Only an organization on file (or on file in the past 7 days) can block.
      // (A stranger may not even see the record: 403 or 404.)
      expect([403, 404]).toContain(
        (await blockDomain(domain, stranger.organizationId)).status,
      );

      const blocked = await blockDomain(domain);
      expect(blocked.status, JSON.stringify(blocked.body)).toBe(200);
      expect(blocked.body.blocked).toMatchObject({
        by: ORGANIZATION_ID,
        canLift: true,
      });
      expect(
        Date.parse(blocked.body.blocked.until) -
          Date.parse(blocked.body.blocked.at),
      ).toBe(DAY);
      expect(blocked.body.canBlock).toBe(false);
      expect((await blockDomain(domain)).status).toBe(409);

      // Signed or not, everything from the domain is refused (domain_blocked).
      await expectConnection(context, domain, keys.app, { refused: /blocked/ });
      expect(await connectFrom(context, domain, undefined)).toMatchObject({
        refused: expect.stringMatching(/blocked/),
      });

      // An organization not on file can't lift it either.
      expect([403, 404]).toContain(
        (await liftBlock(domain, stranger.organizationId)).status,
      );
      const lifted = await liftBlock(domain);
      expect(lifted.status, JSON.stringify(lifted.body)).toBe(200);
      expect(lifted.body.blocked).toBeNull();
      expect((await liftBlock(domain)).status).toBe(409);
      await expectConnection(context, domain, keys.app, {
        title: domain,
        unsigned: false,
      });
      expect((await domainRecord(domain)).blocked).toBeNull();
    } finally {
      unpublishDocument(domain);
    }
  });
});
