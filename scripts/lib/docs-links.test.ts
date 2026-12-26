import { describe, expect, it } from "vitest";
import { headingAnchors, relativeLinks } from "./docs-links";

describe("documentation link extraction", () => {
  it("reports relative links with their line and ignores external targets", () => {
    const markdown = [
      "See [design](docs/design.md) and [scope](../ci.md#test-tiers).",
      "[web](https://example.com/a.md) [mail](mailto:a@example.com)",
      '[same page](#rules) ![image](a%20b.png "Title")',
      "[ref]: ./other.md",
    ].join("\n");
    expect(relativeLinks(markdown)).toEqual([
      { line: 1, path: "docs/design.md", anchor: "" },
      { line: 1, path: "../ci.md", anchor: "test-tiers" },
      { line: 3, path: "", anchor: "rules" },
      { line: 3, path: "a b.png", anchor: "" },
      { line: 4, path: "./other.md", anchor: "" },
    ]);
  });

  it("does not read links from code", () => {
    expect(relativeLinks("```md\n[a](missing.md)\n```\n`[b](missing.md)` [c](found.md)")).toEqual([
      { line: 4, path: "found.md", anchor: "" },
    ]);
  });

  it("derives GitHub anchors, including punctuation, code, links and duplicates", () => {
    expect([
      ...headingAnchors(
        "# One: `two` & three\n## [Linked](x.md) part\n## Same\n## Same\n```\n# not a heading\n```",
      ),
    ]).toEqual(["one-two--three", "linked-part", "same", "same-1"]);
  });
});
