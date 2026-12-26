/** A relative Markdown link and the line that holds it. */
export interface DocumentLink {
  readonly line: number;
  readonly path: string;
  readonly anchor: string;
}

/** Blanks fenced blocks and inline code, keeping line numbers intact. */
function withoutCode(markdown: string): string {
  let fence: string | undefined;
  return markdown
    .split("\n")
    .map((line) => {
      const marker = /^\s*(`{3,}|~{3,})/u.exec(line)?.[1];
      if (fence !== undefined) {
        if (marker !== undefined && marker.startsWith(fence)) {
          fence = undefined;
        }
        return "";
      }
      if (marker !== undefined) {
        fence = marker;
        return "";
      }
      return line.replace(/(`+)(?:(?!\1).)+\1/gu, "");
    })
    .join("\n");
}

/** Extracts links that point into the repository; external URLs are not checked. */
export function relativeLinks(markdown: string): readonly DocumentLink[] {
  const links: DocumentLink[] = [];
  withoutCode(markdown)
    .split("\n")
    .forEach((text, index) => {
      const targets = [
        ...[...text.matchAll(/\]\(\s*<?([^)\s>]+)>?(?:\s+"[^"]*")?\s*\)/gu)],
        ...[...text.matchAll(/^\s*\[[^\]]+\]:\s+<?([^\s>]+)>?/gu)],
      ];
      for (const [, target] of targets) {
        if (target === undefined || /^(?:[a-z][a-z0-9+.-]*:|\/\/)/iu.test(target)) {
          continue;
        }
        const [path = "", anchor = ""] = target.split("#", 2);
        links.push({ line: index + 1, path: decodeURIComponent(path), anchor });
      }
    });
  return links;
}

/** Computes GitHub's anchor for every heading, including duplicate suffixes. */
export function headingAnchors(markdown: string): ReadonlySet<string> {
  const anchors = new Set<string>();
  const seen = new Map<string, number>();
  let fenced = false;
  for (const line of markdown.split("\n")) {
    if (/^\s*(?:```|~~~)/u.test(line)) {
      fenced = !fenced;
      continue;
    }
    const heading = fenced ? undefined : /^#{1,6}\s+(.+?)\s*#*$/u.exec(line)?.[1];
    if (heading === undefined) {
      continue;
    }
    const base = heading
      .replace(/\[([^\]]*)\]\([^)]*\)/gu, "$1")
      .toLowerCase()
      .replace(/[^\p{L}\p{N}\s_-]/gu, "")
      .replace(/\s/gu, "-");
    const count = seen.get(base) ?? 0;
    seen.set(base, count + 1);
    anchors.add(count === 0 ? base : `${base}-${String(count)}`);
  }
  return anchors;
}
