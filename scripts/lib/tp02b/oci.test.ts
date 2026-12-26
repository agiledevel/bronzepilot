import { describe, expect, it } from "vitest";
import { verifyClosure } from "./oci";
import { syntheticClosure } from "./synthetic";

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
      ({ observed }) => {
        const root = observed.roots[0];
        const object = observed.objects.find((item) => item.digest === root?.index.digest);
        if (object) object.bytes = new Uint8Array(256 * 1024 + 1);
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
        const other = observed.roots[1];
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
      ({ observed }) => {
        const root = observed.roots[0];
        if (root) root.config.size = 512 * 1024 * 1024 + 1;
      },
    ],
  ];
  it.each(faults)("refuses %s without serving bytes", (_name, mutate) => {
    const fixture = syntheticClosure();
    mutate(fixture);
    expect(verifyClosure(fixture.expected, fixture.observed)).toMatchObject({
      kind: "refused",
      synthetic: true,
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
  const digest = (digit: string) => `sha256:${digit.repeat(64)}`;
  it("permits depth 32 and exactly 1 GiB of distinct logical content", async () => {
    const { checkClosureBounds } = await import("./oci");
    expect(
      checkClosureBounds(nested(32), [
        { digest: digest("a"), declaredBytes: 512 * mib },
        { digest: digest("b"), declaredBytes: 512 * mib },
        { digest: digest("a"), declaredBytes: 512 * mib },
      ]),
    ).toEqual({ kind: "within-bounds", synthetic: true, distinctBytes: 1024 * mib });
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
    expect(checkClosureBounds(document, entries)).toEqual({
      kind: "refused",
      synthetic: true,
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
    reason: "root-set",
  });
});
