import { spawnSync } from "node:child_process";
import { chmodSync, existsSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

import { afterEach, describe, expect, it } from "vitest";

const repository = resolve(import.meta.dirname, "..");
const REFUSAL = /--manifest must reference tests\/fixtures\/talos-c4\.json/u;
const KIND_PATHS = ["k135", "k136", "k137"].map(
  (version) => `tests/fixtures/kind/bronzepilot-${version}.yaml`,
);

const scratch: string[] = [];

afterEach(() => {
  for (const directory of scratch.splice(0)) {
    rmSync(directory, { recursive: true, force: true });
  }
});

/**
 * Runs the real launcher with nothing inherited. The only `cargo` on its PATH is
 * a stub that leaves a marker, so nothing can be built or dispatched.
 */
function launch(manifest: string, credentialExists: boolean) {
  const directory = realpathSync(mkdtempSync(join(tmpdir(), "bronzepilot-refusal-")));
  scratch.push(directory);
  const marker = join(directory, "dispatched");
  const cargo = join(directory, "cargo");
  writeFileSync(cargo, `#!/bin/sh\n: > '${marker}'\n`);
  chmodSync(cargo, 0o700);
  const credential = join(directory, "admin.yaml");
  if (credentialExists) {
    writeFileSync(credential, "apiVersion: v1\nkind: Config\n");
  }
  const result = spawnSync(
    process.execPath,
    [
      join(repository, "scripts", "kubernetes-fixture.ts"),
      "--manifest",
      manifest,
      "--admin-kubeconfig",
      credential,
    ],
    { cwd: repository, env: { PATH: directory }, encoding: "utf8", timeout: 30_000 },
  );
  return { status: result.status, stderr: result.stderr, dispatched: existsSync(marker) };
}

// The stub is a POSIX shell script, as for the other shell boundaries in scripts/.
describe.skipIf(process.platform === "win32")("Kubernetes fixture launcher refusal", () => {
  it("control: the C4 manifest reaches the stub cargo", () => {
    const result = launch("tests/fixtures/talos-c4.json", true);
    expect(result.stderr).toBe("");
    expect(result.status).toBe(0);
    expect(result.dispatched).toBe(true);
  });

  it.each(KIND_PATHS)("refuses %s with and without a credential file", (path) => {
    expect(existsSync(join(repository, path)), `${path} is checked in`).toBe(true);
    for (const credentialExists of [true, false]) {
      const result = launch(path, credentialExists);
      expect(result.stderr).toMatch(REFUSAL);
      expect(result.status).toBe(1);
      expect(result.dispatched).toBe(false);
    }
  });
});
