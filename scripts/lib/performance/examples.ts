/** Invented observations for deterministic contract tests; never performance evidence. */
export function observations() {
  const trial = (index: number) => ({
    index,
    launch: {
      coldRequest: 0,
      coldReady: 100 + index * 10,
      exit: 250,
      warmRequest: 300,
      warmReady: 360 + index * 10,
      coldHomeVisible: true,
      warmHomeVisible: true,
      navigationUsable: true,
      cleanExit: true,
    },
    navigation: [
      { destination: "talos", input: 400, frame: 410, selected: true, headingVisible: true },
      { destination: "workloads", input: 500, frame: 520, selected: true, headingVisible: true },
      { destination: "settings", input: 600, frame: 630, selected: true, headingVisible: true },
      { destination: "home", input: 700, frame: 740, selected: true, headingVisible: true },
    ],
    idle: Array.from({ length: 61 }, (_, i) => ({
      timeMs: 740 + i * 1000,
      members: [
        { id: "app", cpuMs: i * 1500, pssBytes: 8388608 + i * 1048576 },
        { id: "helper", cpuMs: i * 400, pssBytes: 1048576 },
        { id: "webview", cpuMs: i * 100, pssBytes: 1048576 },
      ],
    })),
    replay: Array.from({ length: 301 }, (_, i) => ({
      timeMs: i * 1000,
      members: [
        { id: "app", pssBytes: 18874368 + i * 1048576 },
        { id: "helper", pssBytes: 1048576 },
        { id: "webview", pssBytes: 1048576 },
      ],
      completed: i,
      inputMs: i * 1000,
      completionMs: i === 0 || i === 300 ? i * 1000 : i * 1000 + 10,
      drainMs: i === 0 || i === 300 ? i * 1000 : i * 1000 + 20,
      drained: true,
    })),
    replayClosed: true,
    replayCloseMs: 301000,
    probe: {
      subscription: "invented-subscription",
      events: Array.from({ length: 256 }, (_, i) => ({
        sequence: i + 1,
        kind: i % 16 === 0 ? "replacement" : "status",
        connection: i < 128 ? 1 : 2,
        subscription: "invented-subscription",
      })),
    },
  });
  const localTrial = (index: number) => {
    const { launch, navigation, idle } = trial(index);
    return { index, launch, navigation, idle };
  };
  const replayTrial = (index: number) => {
    const { replay, replayClosed, replayCloseMs, probe } = trial(index);
    return { index, replay, replayClosed, replayCloseMs, probe };
  };
  const roster = () => [
    { id: "app", role: "application" },
    { id: "helper", role: "helper" },
    { id: "webview", role: "webview" },
  ];
  return {
    version: 1,
    source: { revision: "a".repeat(40), artifactFormat: "deb", artifactDigest: "b".repeat(64) },
    environment: {
      kind: "simulated",
      cpu: "invented",
      cores: 4,
      ramBytes: 8589934592,
      architecture: "x86_64",
      os: "invented",
      osVersion: "1",
      webview: "invented",
      webviewVersion: "1",
      displayBackend: "invented",
      width: 1280,
      height: 800,
      scale: 1,
      refreshHz: 60,
    },
    method: {
      version: "1",
      clockResolutionMs: 1,
      cadenceMs: 1000,
      repetitions: 5,
      theme: "dark",
      density: "normal",
      input: "keyboard",
    },
    origin: "invented",
    applicationState: "isolated",
    counts: { profiles: 0, clusters: 0, nodes: 0, objects: 0 },
    series: [
      {
        workload: "local",
        roster: roster(),
        load: "local",
        trials: Array.from({ length: 5 }, (_, i) => localTrial(i)),
      },
      {
        workload: "terminal-replay",
        roster: roster(),
        load: "synthetic",
        trials: Array.from({ length: 5 }, (_, i) => replayTrial(i)),
      },
    ],
  };
}

/** A separately supplied invented comparison and reviewed absolute margins. */
export function comparison() {
  const baseline = observations();
  const candidate = observations();
  candidate.source.revision = "c".repeat(40);
  candidate.source.artifactDigest = "d".repeat(64);
  return {
    version: 1,
    baseline,
    candidate,
    policy: {
      scope: "invented",
      conditions: {
        environment: structuredClone(baseline.environment),
        method: structuredClone(baseline.method),
        applicationState: baseline.applicationState,
        counts: structuredClone(baseline.counts),
        workloads: baseline.series.map(({ workload, load, roster }) => ({
          workload,
          load,
          roster: structuredClone(roster),
        })),
      },
      baselineRevision: baseline.source.revision,
      baselineDigest: baseline.source.artifactDigest,
      candidateRevision: candidate.source.revision,
      candidateDigest: candidate.source.artifactDigest,
      methodVersion: "1",
      environment: "simulated",
      margins: [
        "cold-start",
        "warm-start",
        "navigation-talos",
        "navigation-workloads",
        "navigation-settings",
        "navigation-home",
        "idle-cpu-mean",
        "idle-cpu-peak",
        "idle-memory-mean",
        "idle-memory-peak",
        "replay-growth",
        "replay-rate",
        "replay-peak",
      ].map((metric) => ({
        metric,
        load: metric.startsWith("replay-") ? "synthetic" : "local",
        unit: metric.startsWith("idle-cpu")
          ? "%"
          : metric === "replay-rate"
            ? "MiB/min"
            : metric.startsWith("idle-memory") || metric.startsWith("replay-")
              ? "MiB"
              : "ms",
        margin: 0,
        reason: "invented policy",
      })),
    },
  };
}
