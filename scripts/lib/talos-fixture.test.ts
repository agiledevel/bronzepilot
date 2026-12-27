import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, expect, it, vi } from "vitest";
import { parseTalosFixtureArguments, runTalosFixture } from "./talos-fixture";
import type { TalosFixtureInvocation, TalosFixtureResult } from "./talos-fixture";

const names = [
  "reads_and_streams_the_allowlisted_fixture",
  "reads_with_a_reader_identity_and_denies_a_credential_without_the_probe_roles",
  "fails_closed_on_targets_and_authority_that_do_not_match",
  "fails_over_to_a_reachable_allowlisted_endpoint",
] as const;

function withFixture(run: (root: string, argv: string[]) => void): void {
  const base = mkdtempSync(join(tmpdir(), "bronzepilot-talos-contract-"));
  const root = join(base, "repo");
  const fixture = join(root, "tests", "fixtures");
  mkdirSync(fixture, { recursive: true });
  const manifest = join(fixture, "talos-c4.json");
  writeFileSync(
    manifest,
    JSON.stringify({
      schemaVersion: 1,
      fixtureId: "bronzepilot-c4",
      talosVersion: "v1.14.9",
      kubernetesVersion: "v1.36.8",
      contextName: "bronzepilot-c4",
      readerContext: "reader@bronzepilot-c4",
      deniedContext: "etcd:backup@bronzepilot-c4",
      stateDir: "/var/tmp/tpc4/state",
      clusterCidr: "10.79.0.0/24",
      allowedEndpoints: ["10.79.0.2", "10.79.0.3", "10.79.0.4"],
      allowedNodes: ["10.79.0.2", "10.79.0.3", "10.79.0.4", "10.79.0.5"],
      negativeEndpoint: "10.79.0.250",
      kubernetes: {
        endpoint: "https://10.79.0.1:6443",
        expectedServerVersion: "v1.36.8",
        certificateAuthoritySha256: "a".repeat(64),
        contextName: "admin@bronzepilot-c4",
        namespace: "bronzepilot-list-probe",
        serviceAccount: "list-reader",
        role: "list-reader",
        roleBinding: "list-reader",
        podNamePrefix: "list-probe-",
        podCount: 201,
        setupScope: [
          "get_named_namespace",
          "create_namespace",
          "create_service_account",
          "create_namespaced_role",
          "create_namespaced_role_binding",
          "create_201_named_pods",
          "request_service_account_token",
          "create_watch_probe_primary",
          "update_watch_probe_status",
          "delete_watch_probe_primary",
          "recreate_watch_probe_primary",
          "create_watch_probe_after_resume",
        ],
        cleanupScope: [
          "delete_named_pods",
          "delete_named_watch_probe_pods",
          "delete_namespaced_role_binding",
          "delete_namespaced_role",
          "delete_service_account",
          "delete_namespace_after_uid_match",
        ],
      },
      topology: { controlPlanes: 3, workers: 1 },
    }),
  );
  const files = ["admin", "reader", "denied", "talosctl"].map((name) => join(base, name));
  for (const file of files) writeFileSync(file, "synthetic");
  const argv = [
    "node",
    "script",
    "--",
    "--suite",
    "baseline",
    "--manifest",
    manifest,
    "--talosconfig",
    files[0] ?? "",
    "--reader-talosconfig",
    files[1] ?? "",
    "--denied-talosconfig",
    files[2] ?? "",
    "--talosctl",
    files[3] ?? "",
  ];
  try {
    run(root, argv);
  } finally {
    rmSync(base, { recursive: true, force: true });
  }
}

const ok: TalosFixtureResult = { status: 0, signal: null, stdout: "" };
const listing = names.map((name) => `${name}: test`).join("\n") + "\n";
const resultFor = (name: string) =>
  `running 1 test\ntest ${name} ... synthetic-sensitive-output\nok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 8 filtered out; finished in 0.01s\n`;

describe("Talos baseline contract", () => {
  it("resolves the five file references and suite with the pnpm separator", () =>
    withFixture((root, argv) => {
      const args = parseTalosFixtureArguments(argv, root);
      expect(args.suite).toBe("baseline");
      expect(args.manifestPath).toBe(argv[6]);
      expect(args.talosconfigPath).toBe(argv[8]);
      expect(args.readerTalosconfigPath).toBe(argv[10]);
      expect(args.deniedTalosconfigPath).toBe(argv[12]);
      expect(args.talosctlPath).toBe(argv[14]);
    }));
  it.each([
    ["missing suite", (args: string[]) => args.splice(3, 2)],
    [
      "wrong suite",
      (args: string[]) => {
        args[4] = "all";
      },
    ],
    ["duplicate selector", (args: string[]) => args.push("--suite", "baseline")],
    ["unknown selector", (args: string[]) => args.push("--filter", names[0])],
    [
      "missing value",
      (args: string[]) => {
        args.pop();
      },
    ],
    [
      "credential inside repository",
      (args: string[]) => {
        args[8] = args[6] ?? "";
      },
    ],
    [
      "unchecked manifest",
      (args: string[]) => {
        args[6] = args[8] ?? "";
      },
    ],
  ])("rejects %s before dispatch", (_label, mutate) =>
    withFixture((root, argv) => {
      mutate(argv);
      expect(() => parseTalosFixtureArguments(argv, root)).toThrow(
        /suite|option|manifest|credential|config|file|outside|reference/iu,
      );
    }),
  );
  it.each([
    ["old ID", '"fixtureId":"bronzepilot-c4"', '"fixtureId":"talos-pilot-c4-20261009"'],
    ["old version", '"talosVersion":"v1.14.9"', '"talosVersion":"v1.14.2"'],
    [
      "mixed server version",
      '"expectedServerVersion":"v1.36.8"',
      '"expectedServerVersion":"v1.36.5"',
    ],
    ["reader context", '"readerContext":"reader@bronzepilot-c4"', '"readerContext":"reader@other"'],
    [
      "denied context",
      '"deniedContext":"etcd:backup@bronzepilot-c4"',
      '"deniedContext":"admin@bronzepilot-c4"',
    ],
    [
      "endpoint",
      '"allowedEndpoints":["10.79.0.2","10.79.0.3","10.79.0.4"]',
      '"allowedEndpoints":["10.79.0.2","10.79.0.3","10.79.0.8"]',
    ],
    [
      "node",
      '"allowedNodes":["10.79.0.2","10.79.0.3","10.79.0.4","10.79.0.5"]',
      '"allowedNodes":["10.79.0.2","10.79.0.3","10.79.0.4","10.79.0.9"]',
    ],
    [
      "worker-first node order",
      '"allowedNodes":["10.79.0.2","10.79.0.3","10.79.0.4","10.79.0.5"]',
      '"allowedNodes":["10.79.0.5","10.79.0.2","10.79.0.3","10.79.0.4"]',
    ],
    ["negative endpoint", '"negativeEndpoint":"10.79.0.250"', '"negativeEndpoint":"10.79.0.251"'],
    ["admin context", '"contextName":"bronzepilot-c4"', '"contextName":"other"'],
    [
      "Kubernetes endpoint",
      '"endpoint":"https://10.79.0.1:6443"',
      '"endpoint":"https://10.79.0.2:6443"',
    ],
    ["namespace", '"namespace":"bronzepilot-list-probe"', '"namespace":"default"'],
    ["widened scope", '"delete_named_pods"', '"delete_nodes"'],
  ])("rejects manifest with %s before starting a child", (_label, from, to) =>
    withFixture((root, argv) => {
      const manifestPath = argv[6] ?? "";
      const content = readFileSync(manifestPath, "utf8");
      expect(content).toContain(from);
      writeFileSync(manifestPath, content.replace(from, to));
      const args = {
        suite: "baseline" as const,
        repositoryRoot: root,
        manifestPath,
        talosconfigPath: argv[8] ?? "",
        readerTalosconfigPath: argv[10] ?? "",
        deniedTalosconfigPath: argv[12] ?? "",
        talosctlPath: argv[14] ?? "",
      };
      let calls = 0;
      expect(() =>
        runTalosFixture(args, () => {
          calls += 1;
          return ok;
        }),
      ).toThrow(/manifest|identity|scope|context|version|endpoint|node/iu);
      expect(calls).toBe(0);
    }),
  );
  it.each([
    ["old", "/tmp/tpc4/state"],
    ["alternate", "/var/tmp/other/state"],
    ["relative", "var/tmp/tpc4/state"],
    ["trailing slash", "/var/tmp/tpc4/state/"],
    ["traversal", "/var/tmp/tpc4/../tpc4/state"],
    ["missing", undefined],
    ["non-string", 42],
  ])("rejects %s state path before dispatch", (_label, stateDir) =>
    withFixture((root, argv) => {
      const manifestPath = argv[6] ?? "";
      const original = readFileSync(manifestPath, "utf8");
      const field = '"stateDir":"/var/tmp/tpc4/state",';
      expect(original).toContain(field);
      const replacement = stateDir === undefined ? "" : `"stateDir":${JSON.stringify(stateDir)},`;
      writeFileSync(manifestPath, original.replace(field, replacement));
      const args = parseTalosFixtureArguments(argv, root);
      let calls = 0;
      expect(() =>
        runTalosFixture(args, () => {
          calls += 1;
          return ok;
        }),
      ).toThrow("The Kubernetes fixture manifest identity does not match the allowlist.");
      expect(calls).toBe(0);
    }),
  );
  it("rejects ambient Kubernetes selection before dispatch", () =>
    withFixture((root, argv) => {
      vi.stubEnv("KUBECONFIG", "/synthetic/context");
      try {
        expect(() => parseTalosFixtureArguments(argv, root)).toThrow(/KUBECONFIG/u);
      } finally {
        vi.unstubAllEnvs();
      }
    }));
  it("accepts a bounded credential at the upper limit", () =>
    withFixture((root, argv) => {
      writeFileSync(argv[8] ?? "", Buffer.alloc(65536));
      expect(parseTalosFixtureArguments(argv, root).talosconfigPath).toBe(argv[8]);
    }));
  it.each([0, 65537])("rejects an external Talos credential of %i bytes", (length) =>
    withFixture((root, argv) => {
      writeFileSync(argv[8] ?? "", Buffer.alloc(length));
      expect(() => parseTalosFixtureArguments(argv, root)).toThrow(
        /credential|config|bytes|size/iu,
      );
    }),
  );
  it("lists the exact selection before running each of four fixed tests", () =>
    withFixture((root, argv) => {
      const args = {
        suite: "baseline" as const,
        repositoryRoot: root,
        manifestPath: argv[6] ?? "",
        talosconfigPath: argv[8] ?? "",
        readerTalosconfigPath: argv[10] ?? "",
        deniedTalosconfigPath: argv[12] ?? "",
        talosctlPath: argv[14] ?? "",
      };
      const calls: TalosFixtureInvocation[] = [];
      const completed = runTalosFixture(args, (call) => {
        calls.push(call);
        const selected = names.find((name) => call.args.includes(name));
        if (call.args.includes("--list"))
          return { ...ok, stdout: selected === undefined ? listing : `${selected}: test\n` };
        return call.command === "cargo" && selected !== undefined
          ? { ...ok, stdout: resultFor(selected) }
          : ok;
      });
      expect(completed).toEqual(names);
      expect(calls[0]?.command).toBe("pnpm");
      expect(calls[0]?.args).toEqual(["helper:build"]);
      const cargo = calls.slice(1);
      const preflights = cargo.filter((call) => call.args.includes("--list"));
      expect(preflights).toHaveLength(4);
      expect(preflights.every((call) => call.output === "capture")).toBe(true);
      expect(
        preflights.every(
          (call) =>
            call.command === "cargo" &&
            call.args.includes("--list") &&
            call.args.includes("--exact") &&
            call.args.includes("--ignored"),
        ),
      ).toBe(true);
      expect(preflights.map((call) => names.find((name) => call.args.includes(name)))).toEqual(
        names,
      );
      expect(cargo.findLastIndex((call) => call.args.includes("--list"))).toBeLessThan(
        cargo.findIndex((call) => !call.args.includes("--list")),
      );
      expect(
        cargo
          .filter((call) => call.args.includes("--list"))
          .every((call) => call.maxOutputBytes === 65536),
      ).toBe(true);
      const live = cargo.filter((call) => !call.args.includes("--list"));
      expect(live).toHaveLength(4);
      for (const call of live) {
        expect(call.command).toBe("cargo");
        expect(call.output).toBe("capture");
        expect(Number.isSafeInteger(call.maxOutputBytes)).toBe(true);
        expect(call.maxOutputBytes).toBeGreaterThan(0);
        expect(call.maxOutputBytes).toBeLessThanOrEqual(64 * 1024 * 1024);
        expect(call.cwd).toBe(root);
        expect(call.environment).toMatchObject({
          BRONZEPILOT_FIXTURE_MANIFEST: args.manifestPath,
          BRONZEPILOT_FIXTURE_TALOSCONFIG: args.talosconfigPath,
          BRONZEPILOT_FIXTURE_READER_TALOSCONFIG: args.readerTalosconfigPath,
          BRONZEPILOT_FIXTURE_DENIED_TALOSCONFIG: args.deniedTalosconfigPath,
          BRONZEPILOT_FIXTURE_TALOSCTL: args.talosctlPath,
          BRONZEPILOT_FIXTURE_HELPER: join(root, "src-tauri", "binaries", "bronzepilot-helper"),
        });
      }
      expect(live.map((call) => call.args)).toEqual(
        names.map((name) => [
          "test",
          "--manifest-path",
          "src-tauri/Cargo.toml",
          "--locked",
          "--test",
          "talos_fixture",
          "--",
          name,
          "--ignored",
          "--exact",
          "--test-threads=1",
          "--nocapture",
        ]),
      );
    }));
  it("does not disclose live test output when reporting successful cases", () =>
    withFixture((root, argv) => {
      const args = {
        suite: "baseline" as const,
        repositoryRoot: root,
        manifestPath: argv[6] ?? "",
        talosconfigPath: argv[8] ?? "",
        readerTalosconfigPath: argv[10] ?? "",
        deniedTalosconfigPath: argv[12] ?? "",
        talosctlPath: argv[14] ?? "",
      };
      const output = ["log", "info", "warn", "error"] as const;
      const spies = output.map((method) => vi.spyOn(console, method).mockImplementation(() => {}));
      try {
        const completed = runTalosFixture(args, (call) => {
          const selected = names.find((name) => call.args.includes(name));
          if (call.args.includes("--list")) return { ...ok, stdout: `${selected ?? ""}: test\n` };
          return call.command === "cargo" && selected !== undefined
            ? { ...ok, stdout: resultFor(selected) }
            : ok;
        });
        expect(completed).toEqual(names);
        expect(JSON.stringify(spies.flatMap((spy) => spy.mock.calls))).not.toContain(
          "synthetic-sensitive-output",
        );
      } finally {
        for (const spy of spies) spy.mockRestore();
      }
    }));
  it.each(["missing", "extra", "failure", "signal", "start failure"])(
    "does not report success for %s",
    (kind) =>
      withFixture((root, argv) => {
        const args = {
          suite: "baseline" as const,
          repositoryRoot: root,
          manifestPath: argv[6] ?? "",
          talosconfigPath: argv[8] ?? "",
          readerTalosconfigPath: argv[10] ?? "",
          deniedTalosconfigPath: argv[12] ?? "",
          talosctlPath: argv[14] ?? "",
        };
        let live = 0;
        const run = () =>
          runTalosFixture(args, (call) => {
            if (kind === "start failure") throw new Error("synthetic secret");
            if (call.args.includes("--list")) {
              const selected = names.find((name) => call.args.includes(name));
              const valid = selected === undefined ? listing : `${selected}: test\n`;
              return {
                ...ok,
                stdout:
                  kind === "missing" ? "" : kind === "extra" ? `${valid}extra: test\n` : valid,
              };
            }
            if (call.command === "cargo") live += 1;
            if (live === 1 && kind === "failure") return { ...ok, status: 1 };
            if (live === 1 && kind === "signal") return { ...ok, status: null, signal: "SIGTERM" };
            const selected = names.find((name) => call.args.includes(name));
            return call.command === "cargo" && selected !== undefined
              ? { ...ok, stdout: resultFor(selected) }
              : ok;
          });
        let error: unknown;
        try {
          run();
        } catch (caught) {
          error = caught;
        }
        expect(error).toBeInstanceOf(Error);
        expect(error instanceof Error ? error.message : "").toMatch(
          /baseline|stage|test|listing|process/iu,
        );
        expect(error instanceof Error ? error.message : "").not.toContain("synthetic secret");
        expect(live).toBe(kind === "failure" || kind === "signal" ? 1 : 0);
      }),
  );
  it.each(names)(
    "rejects a zero-test execution for %s even after earlier cases passed",
    (missing) =>
      withFixture((root, argv) => {
        const args = {
          suite: "baseline" as const,
          repositoryRoot: root,
          manifestPath: argv[6] ?? "",
          talosconfigPath: argv[8] ?? "",
          readerTalosconfigPath: argv[10] ?? "",
          deniedTalosconfigPath: argv[12] ?? "",
          talosctlPath: argv[14] ?? "",
        };
        const executions: string[] = [];
        let caught: unknown;
        try {
          runTalosFixture(args, (call) => {
            const selected = names.find((name) => call.args.includes(name));
            if (call.args.includes("--list")) return { ...ok, stdout: `${selected ?? ""}: test\n` };
            if (call.command === "cargo" && selected !== undefined) {
              executions.push(selected);
              return {
                ...ok,
                stdout:
                  selected === missing
                    ? "running 0 tests\n\ntest result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 9 filtered out; finished in 0.00s\n"
                    : resultFor(selected),
              };
            }
            return ok;
          });
        } catch (error) {
          caught = error;
        }
        expect(caught).toBeInstanceOf(Error);
        expect(executions).toEqual(names.slice(0, names.indexOf(missing) + 1));
      }),
  );
  it.each([
    [
      "zero tests",
      "running 0 tests\n\ntest result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 9 filtered out; finished in 0.00s\n",
    ],
    [
      "wrong test",
      "running 1 test\ntest another_test ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 8 filtered out; finished in 0.00s\n",
    ],
    [
      "ignored test",
      `running 1 test\ntest ${names[0]} ... ignored\n\ntest result: ok. 0 passed; 0 failed; 1 ignored; 0 measured; 8 filtered out; finished in 0.00s\n`,
    ],
    [
      "two tests",
      `running 2 tests\ntest ${names[0]} ... ok\ntest unexpected ... ok\n\ntest result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 7 filtered out; finished in 0.00s\n`,
    ],
    [
      "failed test with zero exit",
      `running 1 test\ntest ${names[0]} ... FAILED\n\ntest result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 8 filtered out; finished in 0.00s\n`,
    ],
    ["missing summary", `running 1 test\ntest ${names[0]} ... ok\n`],
    ["oversized output", "synthetic-sensitive-output"],
  ])("rejects %s after successful preflight without disclosing output", (_kind, executionOutput) =>
    withFixture((root, argv) => {
      const args = {
        suite: "baseline" as const,
        repositoryRoot: root,
        manifestPath: argv[6] ?? "",
        talosconfigPath: argv[8] ?? "",
        readerTalosconfigPath: argv[10] ?? "",
        deniedTalosconfigPath: argv[12] ?? "",
        talosctlPath: argv[14] ?? "",
      };
      let executions = 0;
      let executionLimit = 0;
      let caught: unknown;
      try {
        runTalosFixture(args, (call) => {
          const selected = names.find((name) => call.args.includes(name));
          if (call.args.includes("--list")) return { ...ok, stdout: `${selected ?? ""}: test\n` };
          if (call.command === "cargo") {
            executions += 1;
            executionLimit = call.maxOutputBytes;
            const stdout =
              _kind === "oversized output"
                ? resultFor(selected ?? "").replace(
                    "synthetic-sensitive-output",
                    `${executionOutput}${"x".repeat(Math.min(call.maxOutputBytes, 64 * 1024 * 1024))}`,
                  )
                : executionOutput;
            return { ...ok, stdout };
          }
          return ok;
        });
      } catch (error) {
        caught = error;
      }
      expect(caught).toBeInstanceOf(Error);
      expect(caught instanceof Error ? caught.message : "").toMatch(
        _kind === "oversized output"
          ? /size|limit|bound|buffer|large|exceed/iu
          : /baseline|stage|test|result|output/iu,
      );
      expect(caught instanceof Error ? caught.message : "").not.toContain(
        "synthetic-sensitive-output",
      );
      expect(executions).toBe(1);
      expect(executionLimit).toBeGreaterThan(0);
      expect(executionLimit).toBeLessThanOrEqual(64 * 1024 * 1024);
    }),
  );
});
