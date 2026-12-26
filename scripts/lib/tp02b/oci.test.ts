import { describe, expect, it } from "vitest";
import { verifyClosure as verifyClosureUnderTest } from "./oci";
import type { ClosureExpectation, ClosureDecision } from "./oci";
import {
  syntheticClosure,
  syntheticDeclaredBlob,
  syntheticDigest,
  syntheticIndexSize,
} from "./synthetic";

function closureReceipt(expected: ClosureExpectation) {
  return {
    run: expected.run,
    target: expected.target,
    ownerIncarnation: expected.currentOwnerIncarnation,
    phase: "consume",
    snapshotId: expected.snapshotId,
    snapshotRun: expected.snapshotRun,
    snapshotOwnerIncarnation: expected.snapshotOwnerIncarnation,
  };
}

function verifyClosure(expected: ClosureExpectation, observed: unknown): ClosureDecision {
  return verifyClosureUnderTest(expected, observed, closureReceipt(expected));
}

describe("D1 synthetic descriptor closure", () => {
  it("accepts the independently pinned complete ordered graph", () => {
    const { expected, observed } = syntheticClosure();
    expect(expected.roots).toHaveLength(11);
    expect(expected.roots.reduce((sum, root) => sum + root.children.length, 0)).toBe(57);
    expect(expected.roots.reduce((sum, root) => sum + 1 + root.layers.length, 0)).toBe(117);
    expect(
      new Set(
        expected.roots.flatMap((root) => [
          root.config.digest,
          ...root.layers.map((layer) => layer.digest),
        ]),
      ).size,
    ).toBe(76);
    const mediaByDigest = new Map<string, Set<string>>();
    for (const root of expected.roots) {
      for (const layer of root.layers) {
        const media = mediaByDigest.get(layer.digest) ?? new Set<string>();
        media.add(layer.mediaType);
        mediaByDigest.set(layer.digest, media);
      }
    }
    expect([...mediaByDigest.values()].filter((media) => media.size === 2)).toHaveLength(12);
    expect(verifyClosure(expected, observed)).toMatchObject({ kind: "verified", synthetic: true });
    const served = expected.roots.flatMap((root) => [root.index.digest, root.manifest.digest]);
    expect(verifyClosure(expected, observed)).toEqual({
      kind: "verified",
      synthetic: true,
      run: expected.run,
      target: expected.target,
      phase: "closure",
      served,
    });
    const shared = expected.roots.filter((root) => root.repository === "example.test/repo-0");
    expect(shared).toHaveLength(2);
    for (const root of shared)
      expect(observed.responses[root.repository]).toContain(root.manifest.digest);
  });

  const faults: [string, (fixture: ReturnType<typeof syntheticClosure>) => void][] = [
    [
      "extra root",
      ({ observed }) => {
        const root = observed.roots[0];
        if (root) observed.roots.push(structuredClone(root));
      },
    ],
    [
      "missing root",
      ({ observed }) => {
        observed.roots.pop();
      },
    ],
    [
      "root pin changed",
      ({ observed }) => {
        const root = observed.roots[0];
        if (root) root.index.digest = `sha256:${"f".repeat(64)}`;
      },
    ],
    [
      "platform variant changed",
      ({ observed }) => {
        const child = observed.roots[0]?.children[0];
        if (child?.platform) child.platform.variant = "changed";
      },
    ],
    [
      "annotation changed",
      ({ observed }) => {
        const child = observed.roots[0]?.children[0];
        if (child) child.annotations = { changed: "yes" };
      },
    ],
    [
      "document media conversion",
      ({ observed }) => {
        const root = observed.roots[0];
        if (root) root.indexDocumentType = "application/vnd.oci.image.index.v1+json";
      },
    ],
    [
      "extra envelope field",
      ({ observed }) => {
        Object.assign(observed, { unexpected: true });
      },
    ],
    [
      "nonselected content served",
      ({ observed }) => {
        const root = observed.roots[0];
        const child = root?.children[0];
        if (root && child) observed.responses[root.repository]?.push(child.digest);
      },
    ],
    [
      "missing reachable response",
      ({ observed }) => {
        const root = observed.roots[0];
        if (root) observed.responses[root.repository] = [];
      },
    ],
    [
      "missing expanded ref",
      ({ expected }) => {
        expected.expandedReferences.pop();
      },
    ],
    [
      "unknown repository query",
      ({ expected }) => {
        const query = expected.queries[0];
        if (query) query.repository = "example.test/not-approved";
      },
    ],
    [
      "oversized document",
      ({ expected, observed }) => {
        const isolated = syntheticIndexSize(256 * 1024 + 1);
        Object.assign(expected, isolated.expected);
        Object.assign(observed, isolated.observed);
      },
    ],
    [
      "missing object",
      ({ observed }) => {
        observed.objects.pop();
      },
    ],
    [
      "extra object",
      ({ observed }) => {
        observed.objects.push({ digest: `sha256:${"0".repeat(64)}`, bytes: new Uint8Array([0]) });
      },
    ],
    [
      "changed bytes",
      ({ observed }) => {
        const object = observed.objects[0];
        if (object) object.bytes[0] = 0;
      },
    ],
    [
      "changed descriptor size",
      ({ observed }) => {
        const root = observed.roots[0];
        if (root) root.config.size += 1;
      },
    ],
    [
      "selected ordinal",
      ({ observed }) => {
        const root = observed.roots[0];
        if (root) root.selectedOrdinal = 1;
      },
    ],
    [
      "reordered index",
      ({ observed }) => {
        const root = observed.roots[0];
        if (root) root.children.reverse();
      },
    ],
    [
      "reordered layers",
      ({ observed }) => {
        const root = observed.roots[0];
        if (root) root.layers.reverse();
      },
    ],
    [
      "foreign URLs",
      ({ observed }) => {
        const layer = observed.roots[0]?.layers[0];
        if (layer) layer.urls = ["https://foreign.invalid/blob"];
      },
    ],
    [
      "media type conversion",
      ({ observed }) => {
        const root = observed.roots[0];
        if (root) root.manifestHttpType = "application/vnd.oci.image.manifest.v1+json";
      },
    ],
    [
      "extra ref",
      ({ expected }) => {
        expected.expandedReferences.push("example.test/extra:tag");
      },
    ],
    [
      "cross repository reachability",
      ({ observed }) => {
        const first = observed.roots[0];
        const other = observed.roots[2];
        if (first && other) observed.responses[first.repository]?.push(other.manifest.digest);
      },
    ],
    [
      "unsupported accept",
      ({ expected }) => {
        const query = expected.queries[0];
        if (query) query.accept = ["application/not-supported"];
      },
    ],
    [
      "overflowing declared blob",
      ({ expected, observed }) => {
        const isolated = syntheticDeclaredBlob(512 * 1024 * 1024 + 1);
        Object.assign(expected, isolated.expected);
        Object.assign(observed, isolated.observed);
      },
    ],
  ];
  it.each(faults)("refuses %s without serving bytes", (_name, mutate) => {
    const fixture = syntheticClosure();
    mutate(fixture);
    const { expected } = fixture;
    const overrides: Record<string, string> = {
      "extra root": "root-set",
      "missing root": "root-set",
      "oversized document": "document-size",
      "overflowing declared blob": "blob-size",
      "unsupported accept": "unacceptable-representation",
    };
    const reason = overrides[_name] ?? _name.toLowerCase().replaceAll(" ", "-");
    const phase =
      _name === "unsupported accept" ||
      _name.includes("repository") ||
      _name.includes("response") ||
      _name.includes("served")
        ? "query"
        : _name.includes("object") || _name === "changed bytes"
          ? "content"
          : "metadata";
    expect(verifyClosure(fixture.expected, fixture.observed)).toMatchObject({
      kind: "refused",
      synthetic: true,
      run: expected.run,
      target: expected.target,
      phase,
      reason,
      served: [],
    });
  });
});

describe("D1 nesting and logical accounting boundaries", () => {
  function nested(depth: number): unknown {
    let value: unknown = 0;
    for (let index = 0; index < depth; index += 1) value = [value];
    return value;
  }
  const mib = 1024 * 1024;
  const context = { run: "run-1", target: "synthetic-closure" };
  const digest = (digit: string) => `sha256:${digit.repeat(64)}`;
  it("permits depth 32 and exactly 1 GiB of distinct logical content", async () => {
    const { checkClosureBounds } = await import("./oci");
    expect(
      checkClosureBounds(
        nested(32),
        [
          { digest: digest("a"), declaredBytes: 512 * mib },
          { digest: digest("b"), declaredBytes: 512 * mib },
          { digest: digest("a"), declaredBytes: 512 * mib },
        ],
        context,
      ),
    ).toEqual({
      kind: "within-bounds",
      synthetic: true,
      run: context.run,
      target: context.target,
      phase: "metadata",
      distinctBytes: 1024 * mib,
    });
  });
  it.each([
    ["depth", nested(33), [], "depth"],
    [
      "single blob",
      nested(1),
      [{ digest: digest("a"), declaredBytes: 512 * mib + 1 }],
      "blob-size",
    ],
    [
      "aggregate",
      nested(1),
      [
        { digest: digest("a"), declaredBytes: 512 * mib },
        { digest: digest("b"), declaredBytes: 512 * mib },
        { digest: digest("c"), declaredBytes: 1 },
      ],
      "store-size",
    ],
    ["negative", nested(1), [{ digest: digest("a"), declaredBytes: -1 }], "invalid-size"],
    [
      "unsafe integer",
      nested(1),
      [{ digest: digest("a"), declaredBytes: Number.MAX_SAFE_INTEGER + 1 }],
      "invalid-size",
    ],
    [
      "conflicting duplicate lengths",
      nested(1),
      [
        { digest: digest("a"), declaredBytes: 1 },
        { digest: digest("a"), declaredBytes: 2 },
      ],
      "invalid-size",
    ],
  ])("rejects %s without allocating declared bytes", async (_label, document, entries, reason) => {
    const { checkClosureBounds } = await import("./oci");
    expect(checkClosureBounds(document, entries, context)).toEqual({
      kind: "refused",
      synthetic: true,
      run: context.run,
      target: context.target,
      phase: "metadata",
      reason,
    });
  });
});

it("binds the earliest closure refusal to the expected run and target", () => {
  const { expected, observed } = syntheticClosure();
  observed.roots.pop();
  observed.objects.pop();
  expect(verifyClosure(expected, observed)).toMatchObject({
    kind: "refused",
    run: expected.run,
    target: expected.target,
    phase: "metadata",
    reason: "root-set",
    served: [],
  });
});

it("refuses an unacceptable digest representation with its exact cause and no served output", () => {
  const { expected, observed } = syntheticClosure();
  const query = expected.queries[1];
  if (!query) throw new Error("synthetic query invariant");
  query.accept = ["application/not-supported"];
  expect(verifyClosure(expected, observed)).toEqual({
    kind: "refused",
    synthetic: true,
    run: expected.run,
    target: expected.target,
    phase: "query",
    reason: "unacceptable-representation",
    served: [],
  });
});

describe("D1 verifier-level total input boundary", () => {
  it("accepts a pinned closure with exactly 8 MiB of actual in-memory bytes", async () => {
    const { syntheticInputCap } = await import("./synthetic");
    const { expected, observed } = syntheticInputCap();
    expect(observed.objects.reduce((sum, item) => sum + item.bytes.length, 0)).toBe(
      8 * 1024 * 1024,
    );
    const blob = observed.objects[0];
    if (!blob) throw new Error("synthetic blob invariant");
    blob.virtual = { advertisedBytes: blob.bytes.length, generatedTailBytes: 0 };
    expect(verifyClosure(expected, observed)).toMatchObject({
      kind: "verified",
      run: expected.run,
      target: expected.target,
      phase: "closure",
      synthetic: true,
    });
  });
  it("refuses an unadvertised virtual byte beyond 8 MiB before serving", async () => {
    const { syntheticInputCap } = await import("./synthetic");
    const { expected, observed } = syntheticInputCap();
    const blob = observed.objects[0];
    if (!blob) throw new Error("synthetic blob invariant");
    expect(observed.objects.reduce((sum, item) => sum + item.bytes.length, 0)).toBe(
      8 * 1024 * 1024,
    );
    blob.virtual = { advertisedBytes: blob.bytes.length, generatedTailBytes: 1 };
    expect(verifyClosure(expected, observed)).toEqual({
      kind: "refused",
      synthetic: true,
      run: expected.run,
      target: expected.target,
      phase: "input",
      reason: "input-limit",
      served: [],
    });
  });
});

describe("D1 verifier declared-store preflight", () => {
  function declaredTotal(expected: ReturnType<typeof syntheticClosure>["expected"]): number {
    const entries = expected.roots.flatMap((root) => [
      root.index,
      root.manifest,
      root.config,
      ...root.layers,
    ]);
    const distinct = new Map(entries.map((entry) => [entry.digest, entry.size]));
    return [...distinct.values()].reduce((sum, size) => sum + size, 0);
  }
  it("rejects one byte over 1 GiB before reading any synthetic blob", async () => {
    const { syntheticLogicalStore } = await import("./synthetic");
    const { expected, observed, blobReads } = syntheticLogicalStore(1);
    expect(declaredTotal(expected)).toBe(1024 * 1024 * 1024 + 1);
    expect(blobReads()).toBe(0);
    expect(verifyClosure(expected, observed)).toEqual({
      kind: "refused",
      synthetic: true,
      run: expected.run,
      target: expected.target,
      phase: "metadata",
      reason: "store-size",
      served: [],
    });
    expect(blobReads()).toBe(0);
  });
  it("lets 1 GiB of declared metadata reach independent blob content validation", async () => {
    const { syntheticLogicalStore } = await import("./synthetic");
    const { expected, observed, blobReads } = syntheticLogicalStore(0);
    expect(declaredTotal(expected)).toBe(1024 * 1024 * 1024);
    expect(blobReads()).toBe(0);
    expect(verifyClosure(expected, observed)).toEqual({
      kind: "refused",
      synthetic: true,
      run: expected.run,
      target: expected.target,
      phase: "content",
      reason: "content-size",
      served: [],
    });
    expect(blobReads()).toBeGreaterThan(0);
  });
});

describe("D1 verifier-level JSON nesting", () => {
  it("accepts independently pinned valid JSON at depth 32", async () => {
    const { syntheticNestedClosure } = await import("./synthetic");
    const { expected, observed } = syntheticNestedClosure(32);
    expect(verifyClosure(expected, observed)).toMatchObject({
      kind: "verified",
      synthetic: true,
      run: expected.run,
      target: expected.target,
      phase: "closure",
    });
  });
  it("refuses independently pinned valid JSON at depth 33", async () => {
    const { syntheticNestedClosure } = await import("./synthetic");
    const { expected, observed } = syntheticNestedClosure(33);
    expect(verifyClosure(expected, observed)).toEqual({
      kind: "refused",
      synthetic: true,
      run: expected.run,
      target: expected.target,
      phase: "metadata",
      reason: "depth",
      served: [],
    });
  });
});

describe("D1 verifier-level original document limit", () => {
  it("accepts a pinned valid JSON index at 256 KiB", async () => {
    const { syntheticIndexSize } = await import("./synthetic");
    const { expected, observed } = syntheticIndexSize(256 * 1024);
    expect(verifyClosure(expected, observed)).toMatchObject({
      kind: "verified",
      synthetic: true,
      run: expected.run,
      target: expected.target,
      phase: "closure",
    });
  });
  it("refuses a correctly pinned valid JSON index one byte over 256 KiB", async () => {
    const { syntheticIndexSize } = await import("./synthetic");
    const { expected, observed } = syntheticIndexSize(256 * 1024 + 1);
    expect(verifyClosure(expected, observed)).toEqual({
      kind: "refused",
      synthetic: true,
      run: expected.run,
      target: expected.target,
      phase: "metadata",
      reason: "document-size",
      served: [],
    });
  });
});

describe("D1 verifier declared-blob preflight", () => {
  it.each([
    [512 * 1024 * 1024, "content", "content-size", true],
    [512 * 1024 * 1024 + 1, "metadata", "blob-size", false],
  ] as const)("checks a declared blob size of %i", async (size, phase, reason, readsExpected) => {
    const { syntheticDeclaredBlob } = await import("./synthetic");
    const { expected, observed, blobReads } = syntheticDeclaredBlob(size);
    expect(verifyClosure(expected, observed)).toEqual({
      kind: "refused",
      synthetic: true,
      run: expected.run,
      target: expected.target,
      phase,
      reason,
      served: [],
    });
    expect(blobReads() > 0).toBe(readsExpected);
  });
});

it("accepts a pinned virtual source with a nonzero generated tail within the byte cap", async () => {
  const { syntheticVirtualClosure } = await import("./synthetic");
  const { expected, observed } = syntheticVirtualClosure();
  const blob = observed.objects[0];
  if (!blob?.virtual) throw new Error("synthetic virtual invariant");
  expect(blob.virtual.generatedTailBytes).toBe(4);
  expect(blob.virtual.advertisedBytes).toBe(7);
  expect(verifyClosure(expected, observed)).toEqual({
    kind: "verified",
    synthetic: true,
    run: expected.run,
    target: expected.target,
    phase: "closure",
    served: expected.roots.flatMap((root) => [root.index.digest, root.manifest.digest]),
  });
});

describe("D1 ownership and snapshot at synthetic consumption", () => {
  it("accepts a current owner receipt bound to its verified snapshot", () => {
    const { expected, observed } = syntheticClosure();
    expect(verifyClosureUnderTest(expected, observed, closureReceipt(expected))).toEqual({
      kind: "verified",
      synthetic: true,
      run: expected.run,
      target: expected.target,
      phase: "closure",
      served: expected.roots.flatMap((root) => [root.index.digest, root.manifest.digest]),
    });
  });
  it.each(["run", "target", "owner", "phase", "snapshot"] as const)(
    "refuses a closure receipt replayed across %s",
    (fault) => {
      const { expected, observed } = syntheticClosure();
      const receipt = closureReceipt(expected);
      if (fault === "run") receipt.run = "run-prior";
      if (fault === "target") receipt.target = "other-target";
      if (fault === "owner") receipt.ownerIncarnation = "owner-a:previous";
      if (fault === "phase") receipt.phase = "prepare";
      if (fault === "snapshot") receipt.snapshotId = "snapshot-prior";
      const reason = fault === "snapshot" ? "snapshot-id" : `ownership-${fault}`;
      expect(verifyClosureUnderTest(expected, observed, receipt)).toEqual({
        kind: "refused",
        synthetic: true,
        run: expected.run,
        target: expected.target,
        phase: "content",
        reason,
        served: [],
      });
    },
  );
  it("refuses a relabeled receipt for a snapshot bound to a previous owner", () => {
    const { expected, observed } = syntheticClosure();
    const receipt = closureReceipt(expected);
    expected.currentOwnerIncarnation = "owner-b:2";
    receipt.ownerIncarnation = expected.currentOwnerIncarnation;
    receipt.snapshotOwnerIncarnation = expected.currentOwnerIncarnation;
    expect(receipt.snapshotOwnerIncarnation).not.toBe(expected.snapshotOwnerIncarnation);
    expect(verifyClosureUnderTest(expected, observed, receipt)).toEqual({
      kind: "refused",
      synthetic: true,
      run: expected.run,
      target: expected.target,
      phase: "content",
      reason: "snapshot-owner",
      served: [],
    });
  });
  it("refuses a byte mutation at consumption after the verified snapshot was hashed", () => {
    const { expected, observed } = syntheticClosure();
    const receipt = closureReceipt(expected);
    const blob = observed.objects[0];
    const root = expected.roots[0];
    if (!blob || !root) throw new Error("synthetic closure invariant");
    const bytes = blob.bytes;
    expect(syntheticDigest(bytes)).toBe(blob.digest);
    const original = bytes[0];
    const response = observed.responses[root.repository];
    if (original === undefined || !response) throw new Error("synthetic byte source invariant");
    let mutated = false;
    Object.defineProperty(observed.responses, root.repository, {
      enumerable: true,
      configurable: true,
      get() {
        if (!mutated) {
          bytes[0] = original ^ 1;
          mutated = true;
        }
        return response;
      },
    });
    const result = verifyClosureUnderTest(expected, observed, receipt);
    expect(mutated).toBe(true);
    expect(result).toEqual({
      kind: "refused",
      synthetic: true,
      run: expected.run,
      target: expected.target,
      phase: "content",
      reason: "snapshot-changed",
      served: [],
    });
  });
  it("refuses consumption without a current ownership receipt", () => {
    const { expected, observed } = syntheticClosure();
    expect(verifyClosureUnderTest(expected, observed, undefined)).toEqual({
      kind: "refused",
      synthetic: true,
      run: expected.run,
      target: expected.target,
      phase: "content",
      reason: "ownership-missing",
      served: [],
    });
  });
});

describe("D1 independently bound snapshot run", () => {
  it("accepts unchanged content when snapshot, receipt and caller share their original run", () => {
    const { expected, observed } = syntheticClosure();
    const receipt = closureReceipt(expected);
    expect(expected.snapshotRun).toBe(expected.run);
    expect(receipt.snapshotRun).toBe(expected.snapshotRun);
    expect(verifyClosureUnderTest(expected, observed, receipt)).toEqual({
      kind: "verified",
      synthetic: true,
      run: expected.run,
      target: expected.target,
      phase: "closure",
      served: expected.roots.flatMap((root) => [root.index.digest, root.manifest.digest]),
    });
  });
  it("refuses coordinated relabeling of a prior snapshot into a new run", () => {
    const { expected, observed } = syntheticClosure();
    const originalContent = structuredClone(observed);
    const originalPins = structuredClone(expected.roots);
    const priorSnapshotRun = expected.snapshotRun;
    const receipt = closureReceipt(expected);
    expected.run = "run-2";
    receipt.run = expected.run;
    receipt.snapshotRun = expected.run;
    expect(receipt.run).toBe(expected.run);
    expect(receipt.snapshotRun).toBe(expected.run);
    expect(expected.snapshotRun).toBe(priorSnapshotRun);
    expect(expected.snapshotRun).not.toBe(expected.run);
    expect(observed).toEqual(originalContent);
    expect(expected.roots).toEqual(originalPins);
    expect(verifyClosureUnderTest(expected, observed, receipt)).toEqual({
      kind: "refused",
      synthetic: true,
      run: expected.run,
      target: expected.target,
      phase: "content",
      reason: "snapshot-run",
      served: [],
    });
  });
});
