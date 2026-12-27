import { realpathSync, statSync } from "node:fs";
import { isAbsolute, relative, resolve, sep } from "node:path";

import { isRecord } from "./validation.ts";
import { TOOLCHAIN_PINS } from "./dev-toolchain.ts";

const FIXTURE_ID = "bronzepilot-c4";
const TALOS_VERSION = TOOLCHAIN_PINS.talosctl;
const EXPECTED_VERSION = "v1.36.8";
const EXPECTED_ENDPOINT = "https://10.79.0.1:6443";
const MAX_CREDENTIAL_BYTES = 4 * 1024 * 1024;
const SETUP_SCOPE = [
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
] as const;
const CLEANUP_SCOPE = [
  "delete_named_pods",
  "delete_named_watch_probe_pods",
  "delete_namespaced_role_binding",
  "delete_namespaced_role",
  "delete_service_account",
  "delete_namespace_after_uid_match",
] as const;

/** Checked identity and exact mutation scope for the one Kubernetes fixture. */
export interface KubernetesFixtureManifest {
  readonly schemaVersion: 1;
  readonly fixtureId: typeof FIXTURE_ID;
  readonly talosVersion: typeof TALOS_VERSION;
  readonly kubernetesVersion: typeof EXPECTED_VERSION;
  readonly contextName: typeof FIXTURE_ID;
  readonly stateDir: "/var/tmp/tpc4/state";
  readonly clusterCidr: "10.79.0.0/24";
  readonly allowedNodes: readonly string[];
  readonly kubernetes: {
    readonly endpoint: typeof EXPECTED_ENDPOINT;
    readonly expectedServerVersion: typeof EXPECTED_VERSION;
    readonly certificateAuthoritySha256: string;
    readonly contextName: "admin@bronzepilot-c4";
    readonly namespace: "bronzepilot-list-probe";
    readonly serviceAccount: "list-reader";
    readonly role: "list-reader";
    readonly roleBinding: "list-reader";
    readonly podNamePrefix: "list-probe-";
    readonly podCount: 201;
    readonly setupScope: typeof SETUP_SCOPE;
    readonly cleanupScope: typeof CLEANUP_SCOPE;
  };
}

/** File references accepted by the Kubernetes fixture command. */
export interface KubernetesFixtureArguments {
  readonly manifestPath: string;
  readonly adminKubeconfigPath: string;
}

/**
 * Validates the fixture manifest against the reviewed fixture identity and
 * mutation scope. A manifest cannot expand the API endpoint, version, namespace,
 * resource names, or setup/cleanup authority.
 *
 * @param value Untrusted JSON parsed from the checked fixture manifest.
 * @throws {Error} When an identity, bound, or allowlisted action differs.
 */
export function parseKubernetesFixtureManifest(value: unknown): KubernetesFixtureManifest {
  if (
    !isRecord(value) ||
    value.schemaVersion !== 1 ||
    value.fixtureId !== FIXTURE_ID ||
    value.talosVersion !== TALOS_VERSION ||
    value.kubernetesVersion !== EXPECTED_VERSION ||
    value.contextName !== FIXTURE_ID ||
    value.stateDir !== "/var/tmp/tpc4/state" ||
    value.clusterCidr !== "10.79.0.0/24" ||
    !isLiteralAddressList(value.allowedNodes)
  ) {
    throw new Error("The Kubernetes fixture manifest identity does not match the allowlist.");
  }

  const kube = value.kubernetes;
  if (
    !isRecord(kube) ||
    kube.endpoint !== EXPECTED_ENDPOINT ||
    kube.expectedServerVersion !== EXPECTED_VERSION ||
    !isFingerprint(kube.certificateAuthoritySha256) ||
    kube.contextName !== "admin@bronzepilot-c4" ||
    kube.namespace !== "bronzepilot-list-probe" ||
    kube.serviceAccount !== "list-reader" ||
    kube.role !== "list-reader" ||
    kube.roleBinding !== "list-reader" ||
    kube.podNamePrefix !== "list-probe-" ||
    kube.podCount !== 201 ||
    !isExactScope(kube.setupScope, SETUP_SCOPE) ||
    !isExactScope(kube.cleanupScope, CLEANUP_SCOPE)
  ) {
    throw new Error("The Kubernetes fixture manifest has an invalid endpoint, identity, or scope.");
  }

  return {
    schemaVersion: 1,
    fixtureId: FIXTURE_ID,
    talosVersion: TALOS_VERSION,
    kubernetesVersion: EXPECTED_VERSION,
    contextName: FIXTURE_ID,
    stateDir: "/var/tmp/tpc4/state",
    clusterCidr: "10.79.0.0/24",
    allowedNodes: value.allowedNodes,
    kubernetes: {
      endpoint: EXPECTED_ENDPOINT,
      expectedServerVersion: EXPECTED_VERSION,
      certificateAuthoritySha256: kube.certificateAuthoritySha256,
      contextName: "admin@bronzepilot-c4",
      namespace: "bronzepilot-list-probe",
      serviceAccount: "list-reader",
      role: "list-reader",
      roleBinding: "list-reader",
      podNamePrefix: "list-probe-",
      podCount: 201,
      setupScope: SETUP_SCOPE,
      cleanupScope: CLEANUP_SCOPE,
    },
  };
}

/**
 * Resolves the strict CLI contract and refuses ambient Kubernetes selection.
 *
 * @param argv Process arguments, including the script path.
 * @param repositoryRoot Absolute repository root.
 * @param environment Process environment, injected to make rejection testable.
 * @throws {Error} When arguments, paths, file sizes, or ambient context are unsafe.
 */
export function parseKubernetesFixtureArguments(
  argv: readonly string[],
  repositoryRoot: string,
  environment: NodeJS.ProcessEnv,
): KubernetesFixtureArguments {
  rejectAmbientKubeconfig(environment);
  const options = parseFixtureOptions(argv, ["--manifest", "--admin-kubeconfig"]);
  const root = realpathSync(repositoryRoot);
  return {
    manifestPath: checkedFixtureManifestPath(options.get("--manifest"), root),
    adminKubeconfigPath: checkedFixtureCredentialPath(
      options.get("--admin-kubeconfig"),
      root,
      "--admin-kubeconfig",
      MAX_CREDENTIAL_BYTES,
    ),
  };
}

/** Rejects ambient Kubernetes credential selection before running a fixture. */
export function rejectAmbientKubeconfig(environment: NodeJS.ProcessEnv): void {
  if (environment.KUBECONFIG !== undefined && environment.KUBECONFIG.length > 0) {
    throw new Error(
      "Unset KUBECONFIG; the fixture harness accepts explicit credential files only.",
    );
  }
}

/** Reads unique fixture flag-value pairs with an optional leading pnpm separator. */
export function parseFixtureOptions(
  argv: readonly string[],
  allowed: readonly string[],
): ReadonlyMap<string, string> {
  const options = new Map<string, string>();
  for (let index = argv[2] === "--" ? 3 : 2; index < argv.length; index += 2) {
    const key = argv[index];
    const value = argv[index + 1];
    if (
      key === undefined ||
      !allowed.includes(key) ||
      value === undefined ||
      value.length === 0 ||
      value.startsWith("--") ||
      options.has(key)
    ) {
      throw new Error(
        `Invalid fixture option. Use only ${allowed.join(", ")} with one value each.`,
      );
    }
    options.set(key, value);
  }
  return options;
}

/** Resolves the canonical manifest path or rejects a different fixture file. */
export function checkedFixtureManifestPath(value: string | undefined, root: string): string {
  const { path } = resolveFixtureFile(value, root, "--manifest");
  if (path !== resolve(root, "tests", "fixtures", "talos-c4.json")) {
    throw new Error("--manifest must reference tests/fixtures/talos-c4.json.");
  }
  return path;
}

/** Resolves an external regular credential file with a nonzero bounded byte length. */
export function checkedFixtureCredentialPath(
  value: string | undefined,
  root: string,
  flag: string,
  maxBytes: number,
): string {
  const { path, size } = resolveFixtureFile(value, root, flag);
  const fromRoot = relative(root, path);
  if (!isAbsolute(fromRoot) && fromRoot !== ".." && !fromRoot.startsWith(`..${sep}`)) {
    throw new Error(`${flag} must reference a file outside this repository.`);
  }
  if (size === 0 || size > maxBytes) {
    throw new Error(`${flag} must reference a credential file of 1–${String(maxBytes)} bytes.`);
  }
  return path;
}

/** Resolves a readable regular file reference and keeps input paths out of errors. */
export function resolveFixtureFile(
  value: string | undefined,
  root: string,
  flag: string,
): { path: string; size: number } {
  if (value === undefined || value.length === 0) {
    throw new Error(`${flag} is required and must reference a file.`);
  }
  try {
    const path = realpathSync(resolve(root, value));
    const info = statSync(path);
    if (info.isFile()) {
      return { path, size: info.size };
    }
  } catch {
    throw new Error(`${flag} must reference an accessible regular file.`);
  }
  throw new Error(`${flag} must reference a regular file.`);
}

function isLiteralAddressList(value: unknown): value is string[] {
  return (
    Array.isArray(value) &&
    value.length === 4 &&
    value.every((item: unknown) => typeof item === "string" && /^10\.79\.0\.[2-5]$/u.test(item)) &&
    new Set(value).size === value.length
  );
}

function isFingerprint(value: unknown): value is string {
  return typeof value === "string" && /^[a-f0-9]{64}$/u.test(value);
}

function isExactScope(value: unknown, expected: readonly string[]): boolean {
  return (
    Array.isArray(value) &&
    value.length === expected.length &&
    value.every((item: unknown, index: number) => item === expected[index])
  );
}
