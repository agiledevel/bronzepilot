/**
 * Dormant, reviewed data for the three kind clusters of TP04a. Nothing here runs
 * kind, Docker or a cluster request, and only tests import this module.
 *
 * Contract stub: the implementer fills both functions.
 */

/** Name of one reviewed kind profile; context, cluster and user are `kind-<name>`. */
export type KindProfileName = "bronzepilot-k135" | "bronzepilot-k136" | "bronzepilot-k137";

/**
 * Renders the exact expected configuration text of one profile.
 *
 * @param _profile Reviewed profile name.
 */
export function renderKindConfig(_profile: KindProfileName): string {
  throw new Error("Contract stub: renderKindConfig is not implemented.");
}

/**
 * Accepts only the canonical, symlink-free file
 * `tests/fixtures/kind/<profile>.yaml` below the repository root, of at most
 * 4096 bytes and byte-identical to {@link renderKindConfig}.
 *
 * @param _value Untrusted file reference, absolute or relative to the root.
 * @param _repositoryRoot Absolute repository root.
 * @returns The profile that the file belongs to.
 * @throws {Error} For anything else, with a message that contains
 * "kind configuration" and no file content.
 */
export function checkedKindConfig(_value: string, _repositoryRoot: string): KindProfileName {
  throw new Error("Contract stub: checkedKindConfig is not implemented.");
}
