/** Inputs for an offline draft assembled from four isolated matrix downloads. */
export interface DraftAssetInput {
  readonly downloads: string;
  readonly selectionFile: string;
  readonly output: string;
  readonly notes: string;
  readonly preview: string;
  readonly revision: string;
  readonly version: string;
}

/** Reads the version-specific reviewed selection, rejecting malformed or unsafe files. */
export async function readDraftTargets(
  _file: string,
  _version: string,
): Promise<readonly string[]> {
  throw new Error("Draft selection is not implemented.");
}

/** Verifies all matrix downloads and creates a fresh, checksummed draft staging directory. */
export async function assembleDraftAssets(_input: DraftAssetInput): Promise<readonly string[]> {
  throw new Error("Draft assembly is not implemented.");
}

/** Rechecks exact manifest membership and staged bytes before any upload. */
export async function verifyDraftAssets(
  _directory: string,
  _expected: readonly string[],
): Promise<void> {
  throw new Error("Draft verification is not implemented.");
}
