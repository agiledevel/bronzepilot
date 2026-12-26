/** Immutable artifact identity supplied with an observation document. */
export interface ArtifactIdentity {
  revision: string;
  artifactFormat: string;
  artifactDigest: string;
}

/** A named owned process and cumulative counters, with PSS in bytes. */
export interface ProcessSample {
  id: string;
  pssBytes: number;
  cpuMs?: number;
}

/** A single monotonic resource sample. */
export interface ResourcePoint {
  timeMs: number;
  members: ProcessSample[];
  completed?: number;
  inputMs?: number;
  completionMs?: number;
  drainMs?: number;
  drained?: boolean;
}

/** An ordered trial; times are monotonic milliseconds, not calculated latencies. */
export interface LocalTrial {
  index: number;
  launch: {
    coldRequest: number;
    coldReady: number;
    exit: number;
    warmRequest: number;
    warmReady: number;
    coldHomeVisible: boolean;
    warmHomeVisible: boolean;
    navigationUsable: boolean;
    cleanExit: boolean;
  };
  navigation: Array<{
    destination: string;
    input: number;
    frame: number;
    selected: boolean;
    headingVisible: boolean;
  }>;
  idle: ResourcePoint[];
}

/** A synthetic replay trial, with ordered completion and drain observations. */
export interface ReplayTrial {
  index: number;
  replay: ResourcePoint[];
  replayClosed: boolean;
  replayCloseMs: number;
  probe: {
    subscription: string;
    events: Array<{ sequence: number; kind: string; connection: number; subscription: string }>;
  };
}

/** The versioned input boundary; all fields come from declared observations. */
export interface ObservationDocument {
  version: number;
  source: ArtifactIdentity;
  environment: {
    kind: string;
    cpu: string;
    cores: number;
    ramBytes: number;
    architecture: string;
    os: string;
    osVersion: string;
    webview: string;
    webviewVersion: string;
    displayBackend: string;
    width: number;
    height: number;
    scale: number;
    refreshHz: number;
  };
  method: {
    version: string;
    clockResolutionMs: number;
    cadenceMs: number;
    repetitions: number;
    theme: string;
    density: string;
    input: string;
  };
  origin: string;
  applicationState: string;
  counts: { profiles: number; clusters: number; nodes: number; objects: number };
  series: Array<{ workload: string; load: string; trials: Array<LocalTrial | ReplayTrial> }>;
}

/** Validate an untrusted observation document; reject incomplete or unsafe input without echoing it. */
export function parseObservations(_input: unknown): ObservationDocument {
  throw new Error("observation contract not implemented");
}
