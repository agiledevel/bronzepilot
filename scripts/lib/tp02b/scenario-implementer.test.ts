import { expect, it } from "vitest";

import { verifyScenario } from "./receipts.ts";
import { syntheticDigest, syntheticScenario } from "./synthetic.ts";

it("refuses a same-length journal byte change after hashing even when the JSON value is identical", () => {
  const { expected, trace, bindings } = syntheticScenario();
  const encoder = new TextEncoder();
  const compact = new TextDecoder().decode(trace.journal);
  const original = `{ ${compact.slice(1)}`;
  trace.journal = encoder.encode(original);
  trace.journalBytes = trace.journal.byteLength;
  const digest = syntheticDigest(trace.journal);
  bindings.durableCommit.journalDigest = digest;
  expect(verifyScenario(expected, trace, bindings)).toMatchObject({ kind: "complete" });

  const changed = `${compact.slice(0, -1)} }`;
  trace.journal = encoder.encode(changed);
  expect(trace.journal.byteLength).toBe(trace.journalBytes);
  expect(JSON.parse(changed)).toEqual(JSON.parse(original));
  expect(syntheticDigest(trace.journal)).not.toBe(digest);
  expect(bindings.durableCommit.journalDigest).toBe(digest);
  expect(verifyScenario(expected, trace, bindings)).toMatchObject({
    kind: "incomplete",
    phase: "evidence",
    reason: "journal-content",
    success: false,
  });
});
