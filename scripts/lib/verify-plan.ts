import { isDocumentationPath } from "./ci-scope.ts";

/** Independently selectable sets of local checks. */
export const VERIFY_GROUPS = [
  "quick",
  "docs",
  "browser",
  "go",
  "rust",
  "supply",
  "native",
  "package",
] as const;

/** A set of checks that `pnpm verify` selects as a unit. */
export type VerifyGroup = (typeof VERIFY_GROUPS)[number];

/** One command whose exit status decides a check. */
export interface VerifyStep {
  readonly name: string;
  readonly command: readonly [string, ...string[]];
  /** Repository-relative working directory; the root when absent. */
  readonly directory?: string;
}

/**
 * Steps that share an output directory or build lock and therefore run in order.
 * Different lanes share nothing and run at the same time.
 */
export interface VerifyLane {
  readonly group: VerifyGroup;
  readonly steps: readonly VerifyStep[];
}

const pnpm = (script: string): VerifyStep => ({ name: script, command: ["pnpm", script] });
const cargo = (name: string, subcommand: string, ...args: string[]): VerifyStep => ({
  name,
  command: [
    "cargo",
    subcommand,
    "--manifest-path",
    "src-tauri/Cargo.toml",
    ...(subcommand === "fmt" ? [] : ["--locked"]),
    ...args,
  ],
});
const go = (name: string, ...args: string[]): VerifyStep => ({
  name,
  command: ["go", ...args],
  directory: "helper",
});

/** Every local check, in the same form that CI runs it. */
export const VERIFY_LANES: readonly VerifyLane[] = [
  { group: "quick", steps: [pnpm("format:check")] },
  { group: "quick", steps: [pnpm("lint")] },
  { group: "quick", steps: [pnpm("lint:svelte")] },
  { group: "quick", steps: [pnpm("test:run")] },
  { group: "docs", steps: [pnpm("docs:check")] },
  { group: "browser", steps: [pnpm("test:e2e")] },
  {
    group: "go",
    steps: [
      { name: "go format", command: ["node", "scripts/go-format-check.ts"] },
      go("go vet", "vet", "./..."),
      go("go test", "test", "./..."),
      go("go race", "test", "-race", "./..."),
      go("go mod verify", "mod", "verify"),
    ],
  },
  {
    // Cargo serialises commands that share `target/debug`.
    group: "rust",
    steps: [
      cargo("rust format", "fmt", "--all", "--", "--check"),
      cargo("clippy", "clippy", "--all-targets", "--", "-D", "warnings"),
      cargo(
        "clippy native-test",
        "clippy",
        "--all-targets",
        "--features",
        "native-test",
        "--",
        "-D",
        "warnings",
      ),
      cargo("rust test", "test", "--all-targets"),
      cargo("rust test native-test", "test", "--all-targets", "--features", "native-test"),
      cargo("rust doctest", "test", "--doc"),
      cargo("rust doc", "doc", "--no-deps"),
      pnpm("contracts:check"),
    ],
  },
  { group: "supply", steps: [pnpm("audit:npm")] },
  { group: "supply", steps: [pnpm("audit:go")] },
  {
    group: "supply",
    steps: [
      { name: "cargo audit", command: ["cargo", "audit", "--file", "src-tauri/Cargo.lock"] },
      pnpm("advisories:check"),
    ],
  },
  { group: "supply", steps: [pnpm("inventory:check")] },
  { group: "supply", steps: [pnpm("notices:check")] },
  // Native and production builds write the same release executable, and the
  // production exclusion check must read the production one.
  { group: "native", steps: [pnpm("test:native")] },
  { group: "package", steps: [pnpm("desktop:build"), pnpm("production:check")] },
];

const EVERY_GROUP: readonly VerifyGroup[] = VERIFY_GROUPS;

const RULES: readonly (readonly [RegExp, readonly VerifyGroup[]])[] = [
  // The typed IPC client is the renderer's half of the native boundary.
  [/^src\/lib\/ipc\//u, ["quick", "browser", "rust", "native", "package"]],
  // Pull request CI has no native tier, so renderer changes run it here.
  [/^src\//u, ["quick", "browser", "native", "package"]],
  [/^tests\/e2e\//u, ["quick", "browser"]],
  [/^tests\/native/u, ["quick", "native"]],
  [/^src-tauri\/(?:src|tests|examples|migrations)\//u, ["quick", "rust", "native", "package"]],
  [/^helper\/.*\.go$/u, ["go", "rust", "supply", "native", "package"]],
  [/^scripts\//u, ["quick", "supply", "go", "rust", "native", "package"]],
  [/^legal\//u, ["quick", "supply"]],
];

/**
 * Selects the groups whose inputs a set of repository paths can change.
 *
 * Manifests, lockfiles, configuration, schemas and any path without a rule
 * select every group, so an unknown input is never treated as irrelevant.
 */
export function groupsForPaths(paths: readonly string[]): ReadonlySet<VerifyGroup> {
  const selected = new Set<VerifyGroup>();
  for (const path of paths) {
    const groups = isDocumentationPath(path)
      ? (["docs"] as const)
      : (RULES.find(([pattern]) => pattern.test(path))?.[1] ?? EVERY_GROUP);
    for (const group of groups) {
      selected.add(group);
    }
  }
  // Formatting covers Markdown too, and a renamed file can break a link.
  if (selected.size > 0) {
    selected.add("docs");
    selected.add("quick");
  }
  return selected;
}

/** Joins the native and package lanes, which write the same release executable. */
export function lanesForGroups(groups: ReadonlySet<VerifyGroup>): readonly VerifyLane[] {
  const lanes = VERIFY_LANES.filter((lane) => groups.has(lane.group));
  const release = lanes.filter((lane) => lane.group === "native" || lane.group === "package");
  if (release.length < 2) {
    return lanes;
  }
  return [
    ...lanes.filter((lane) => !release.includes(lane)),
    { group: "native", steps: release.flatMap((lane) => lane.steps) },
  ];
}

const FAILURE_LINE =
  /(?:^|\s)(?:error(?:\[\w+\])?:|FAIL\b|--- FAIL|✖|✘|×|panicked at|AssertionError|\w*Error:)/u;
const CONTEXT_BEFORE = 2;
const CONTEXT_AFTER = 18;
const MAX_LINE = 200;

/** Removes terminal colour sequences so saved logs can be searched as text. */
export function stripAnsi(text: string): string {
  // eslint-disable-next-line no-control-regex -- the escape byte is the subject.
  return text.replace(/\u001b\[[0-9;?]*[A-Za-z]/gu, "");
}

/** Returns the first failure with context, or the end of a log without a marker. */
export function firstFailure(output: string): readonly string[] {
  const lines = output.split("\n").filter((line) => line.trim() !== "");
  const index = lines.findIndex((line) => FAILURE_LINE.test(line));
  const excerpt =
    index === -1
      ? lines.slice(-CONTEXT_AFTER)
      : lines.slice(Math.max(0, index - CONTEXT_BEFORE), index + CONTEXT_AFTER);
  return excerpt.map((line) => (line.length > MAX_LINE ? `${line.slice(0, MAX_LINE)}…` : line));
}

/** Reads the executed test count from the output of the runners used here. */
export function testTotals(output: string): string {
  const sum = (pattern: RegExp): number =>
    [...output.matchAll(pattern)].reduce((total, match) => total + Number(match[1]), 0);
  const passed =
    sum(/^test result: \w+\. (\d+) passed/gmu) ||
    sum(/^\s+Tests\s.*?(\d+) passed/gmu) ||
    sum(/^\s+(\d+) passed \(/gmu) ||
    sum(/\] (\d+) passing \(/gmu);
  return passed === 0 ? "" : `${String(passed)} passed`;
}
