# TP08 performance harness

TP08a validates private observation records and calculates distributions and budget results offline. TP08b owns measurement on the final Linux package after TP07, review of the baseline and margins, and replay of the policy against a candidate and a deliberate overrun. The initial scale targets come from the [design](../design.md#verification-strategy). [TP29](../milestone-2.md#m29--qualify-the-milestone-and-prepare-the-creation-handoff) owns qualification at that scale.

## Commands

Use the repository-pinned Node from the workspace root. Each command reads one UTF-8 JSON document from stdin and emits at most one JSON report on stdout. Keep observations and comparison documents private.

```sh
node scripts/performance.ts measure < observations.json
node scripts/performance.ts check < comparison.json
```

Exit 0 means the supplied records meet collection requirements or the comparison passes on those records. Exit 1 means at least one budget overran. Exit 2 means invalid, incomplete or incomparable data, an I/O failure or the 30-second input deadline. Objects with duplicate keys are invalid, including identical values and equivalent escaped key spellings. Interrupt and termination exit 130 and 143 respectively, including while stdout is blocked. Discard output from an interrupted invocation because a write may already have started. Diagnostics use fixed text on stderr. A document can contain up to 8 MiB, 16 levels of nesting, 8 series, 5 trials per series and 512 resource points per trial. Individual labels are limited to 128 characters. The result limit is 1 MiB.

### Replay an invented example

Run the following in a shell with pipeline failures enabled. Each invented workload supplies its own roster with `app`, `helper` and `webview` IDs, and each resource point includes all three. The initial and final replay PSS points share the respective drain timestamps. The first command collects five trials per workload. The next compares identical distributions from two invented artifact identities using zero margins and a policy containing the reviewed conditions. The third adjusts only the candidate's last cold-ready marker and exits 1 with a 240 ms p95 against the original 140 ms ceiling. Both comparisons report the checked loads and each capture's coverage.

```sh
set -o pipefail
node --input-type=module -e 'import { observations } from "./scripts/lib/performance/examples.ts"; console.log(JSON.stringify(observations()));' |
  node scripts/performance.ts measure
node --input-type=module -e 'import { comparison } from "./scripts/lib/performance/examples.ts"; console.log(JSON.stringify(comparison()));' |
  node scripts/performance.ts check
node --input-type=module -e '
  import { comparison } from "./scripts/lib/performance/examples.ts";
  const input = comparison();
  input.candidate.series[0].trials[4].launch.coldReady += 100;
  console.log(JSON.stringify(input));
' | node scripts/performance.ts check
```

Every report, including the overrun, contains this evidence field.

```json
{
  "evidence": {
    "basis": "declared-observations",
    "acquisition": "unverified",
    "packageQualification": "not-established"
  }
}
```

## Acquire observations for TP08b

Record one version 1 document per environment and run. Use the field names in the [version 1 validator](../../scripts/lib/performance/observations.ts). Retain the private document with the acquisition notes so another person can replay it. The JSON report carries the source revision, artifact digest, method version and evidence classes. Hardware details, application-state labels and process identities stay in the private record.

1. Record the full build commit, installer format and verified lowercase SHA-256 digest under `source`. Record a sanitized CPU model and logical core count, RAM in bytes, architecture, OS and version, WebView engine and version, and display backend, width and height in pixels, scale and refresh in Hz under `environment`. Use short printable ASCII labels for metadata. Omit machine names, usernames, paths and unique host identifiers.
2. Declare the environment as `packaged-native`, `test-webview`, `browser` or `simulated`. Set `origin` to `observed` for actual observations or `invented` for examples. Set the method version to string `"1"`, cadence to 1000 ms, repetitions to 5, and record clock resolution in ms, theme, density and input method. Use an isolated application state and record its label in `applicationState`. Keep these conditions fixed for the reference and candidate. Use display and input settings from the declared method throughout each series.
3. Record represented profiles, active clusters, nodes in one cluster and discovered objects in `counts`. Use a `local` workload with `local` load for launch, navigation and idle, and `terminal-replay` with `synthetic` load for Diagnostics replay. The `imported-cluster` workload accepts separately acquired `real-cluster` local-format observations. That designation grants no access. Each supplied series has exactly five trials indexed 0 through 4. Retain all attempts. An incomplete attempt requires investigation and a new, fully documented series.
4. Use one monotonic timebase per trial. Record an external timestamped frame sequence and synchronize its origin to the resource observer's monotonic clock. For constant-rate capture at F frames/s, count from frame zero and transcribe frame i as `i × 1000 / F` ms. For timestamped variable-rate capture use the actual frame timestamps relative to the trial origin. Record capture rate, synchronization and rounding in the private notes. Use the first frame that visibly presents each marker, and declare the coarsest observer precision in `clockResolutionMs`. Keep fractional milliseconds when available. Reject missing or ambiguous markers, dropped frames at endpoints and unstable synchronization.

### Local trials

- Begin with a fresh isolated application state. Record the launch request at `coldRequest` and the first visible frame with Home and usable primary navigation at `coldReady`. Record the clean process exit at `exit`. Relaunch the same application state and record `warmRequest` and `warmReady` using the same endpoints. Confirm the three visibility and navigation flags and `cleanExit`. Cold denotes the first process launch with fresh application state. OS caches are uncontrolled. Use ordinary app shutdown and leave host caches and other workloads alone.
- From the warm Home screen, navigate to Talos, Workloads, Settings and Home in that order. Record the input marker at `input` and the first frame showing both the selected primary navigation state and target heading at `frame`. Record the lowercase `destination`, `selected` and `headingVisible`. Use the observable shell states exercised by the [shell](../../tests/e2e/shell.spec.ts) and [workloads](../../tests/e2e/workloads.spec.ts) tests.
- Sample idle on the final Home screen with no active sessions or load. Start at the Home readiness frame and take 61 points including that first point, one per second for 60 s. Store the observed time in `timeMs` and the per-process memory and cumulative CPU readings in `members`. Keep scheduled ticks within ±100 ms of the start plus the tick index times 1000 ms. Calculations use actual elapsed intervals.

### Linux resource fields

In the authorized later capture, identify the full isolated application, helper and WebView process tree independently of the resource samples. Exclude the observer. Record a separate `roster` of `{ "id": "...", "role": "..." }` entries for each workload. Use the roles `application`, `helper` and `webview`, each represented at least once. Give each distinct process a unique anonymous ID. Keep the roster stable across the workload's trials, mapping private PID and start-time pairs to the declared IDs separately for each trial. Match every point, including tick zero, to the full roster with each ID appearing once. Reject changing or incomplete membership, ambiguous ownership, a disappeared counter or a counter reset. The CLI validates the supplied roster and samples offline.

- For idle CPU, read user and system ticks from fields 14 and 15 of `/proc/PID/stat` after accounting for the parenthesized process name. Use field 22 for process start time. Read the clock tick frequency in ticks per second from `getconf CLK_TCK`. Store `cpuMs = (userTicks + systemTicks) × 1000 / ticksPerSecond` for each process, without adding child CPU that is already sampled independently.
- For memory, read the `Pss` total in KiB from `/proc/PID/smaps_rollup`. Transcribe `pssBytes = Pss × 1024` per process for both idle and replay. Use the timestamped resource point to group counters read at the same tick. Reject a tick if timing or attribution is ambiguous.

Idle CPU uses the total CPU delta divided by elapsed time, times 100, so one busy logical core is 100%. The mean uses the full trial and the peak uses the largest interval. Idle memory reports the mean and peak across the 61 samples in MiB.

### Terminal replay trials

From Settings → Diagnostics → Terminal, start ready with drained buffers and completion count 0. Take the initial PSS sample only once that state is observed. Record its origin timestamp in `timeMs`, `inputMs`, `completionMs` and `drainMs`. Then press **Next sample** once per second for 300 s with one replacement outstanding at most, following the [observable replay flow](../../tests/native-x11/specialized-views.spec.ts). Record each input, observed completion and drain timestamp, advancing `completed`, confirmed `drained` and sampled PSS. Use the idle tick tolerance for sample and input times. Require the previous drain before the next input. Take the final PSS sample after the last input completes and drains. A shared timestamp is valid at the declared clock resolution when the observer can establish that order. Treat the trial as incomplete if the final sample cannot meet the tick tolerance. Confirm a clean close using `replayClosed` and `replayCloseMs` after the last sample. Replay metrics are signed final minus initial PSS, that difference per minute of actual elapsed time, and peak PSS.

Optional probe context records only anonymous subscription identity, observed sequence, status or replacement kind, and connection ordinal. Use one subscription from sequence 1, continue the sequence across reconnects and include replacements in the 256-event total. A count is supplemental evidence. The [application IPC protocol](../protocol/application-ipc.md#streaming-results) governs the stream itself.

## Review and apply a budget

For each metric the measurement report retains values in trial order and reports n, min, nearest-rank p50 and p95, and max. Nearest rank uses the one-based ceiling of probability times n. With five trials p95 is the maximum. The harness compares unrounded results. Pass and overrun reports list `coverage.checkedLoads` and include `series`, `missing` and `coverage` for both `coverage.baseline` and `coverage.candidate`. Missing load or environment classes appear explicitly with reasons, alongside all seven TP29 gaps for profiles, multi-cluster activity, node scale, discovered objects, paginated queries, virtualized lists and logs. A represented count alone establishes no performance at scale.

Supply a version 1 comparison containing `baseline`, `candidate` and a separately reviewed `policy`. Bind their revision and digest with `baselineRevision`, `baselineDigest`, `candidateRevision` and `candidateDigest`, plus `methodVersion` and `environment`. Record the reviewed baseline's complete `environment`, `method`, `applicationState` and `counts` under `policy.conditions`, along with a `workloads` list containing `workload`, `load` and the complete `roster` for each checked series. The top-level `policy.environment` supplies the reviewed environment class. The environment snapshot pins the remaining hardware and software fields. Both captures must match the reviewed conditions and share an artifact format. Workload and roster ordering may differ. A change to the conditions requires a new review. Use `scope: "invented"` for invented input, `"observed"` for a scoped observation comparison, or `"package"` for declared observed packaged-native records. The package policy requires local and synthetic series with distinct rows. Treat every CLI result as conditional on the supplied data. TP08b independently reviews the actual acquisition, roster attribution and artifact provenance before accepting evidence for installed-package qualification.

For each required metric and load in the baseline report, supply one `margins` row with `metric`, `load`, `unit`, a finite nonnegative absolute `margin` in that unit, and a concise written `reason` tied to the measured baseline. Both captures require local and terminal replay coverage. If imported cluster data is present, its rows remain separate and must be complete on both sides. The check recomputes both reports and uses baseline p95 plus the reviewed margin as each ceiling. Equality passes. Exit 1 reports all overruns with their workload, load, statistic, unit, value and ceiling.
