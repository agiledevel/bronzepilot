# 0015 — Kubernetes watch recovery and acknowledged delivery

- **Status:** accepted; F4 is qualified on Linux, with Kubernetes 1.35/1.37 and other platform qualification tracked separately.
- **Date:** 2026-10-13.
- **Context:** Kubernetes Pod lists need a live continuation without moving cluster credentials or API clients into the renderer. Lists can expire, consumers can stall, and a Pod name can be reused after deletion. The F4 packet caps watch count, queues, batches, object size, recovery, and cancellation.

## Decision

Use the pinned `kube` runtime watcher's list-watch recovery and its `Init`,
`InitApply`, `InitDone`, `Apply`, and `Delete` events. The Rust adapter owns the
watch task, session client, cancellation signal, bounded queue, and cleanup
join under the Kubernetes credential session. It builds replacement
generations in a staging map and only publishes after `InitDone`. Pod maps are
keyed by UID, and the resource version remains opaque.

Expose a Tauri command that creates a session-owned subscription, a channel
command that forwards ordered DTO events, an exact-sequence acknowledgement
command, and a stop command. The renderer validates identity, generation,
sequence, and payload bounds before applying an event, then acknowledges only
after its state transition completes. One event can be outstanding per
subscription; a five-second timeout terminates delivery. Queue and batch
limits, transient retry delays, relist deadlines, and the no-update relist
budget are defined in [application IPC](../protocol/application-ipc.md) and
the F4 plan packet.

### Cancellation cutoff

Each Pod watch has a dispatch gate. The shared watch client's buffer prepares
request futures, and the watch task starts and polls the transport through
response headers under its gate. This applies to initial lists, pagination,
relists, watches, reconnects, and retries. The gate holds at most one attempt
awaiting response headers. Headers, errors, or dropping the request release it.

Cancellation closes the gate before signalling the watch. The cutoff is the
gate closing under the same mutex used for transport calls and polls, so
cancellation waits only for synchronous dispatch work already in progress.
Stop, session close, and shutdown close their gates under the session registry
lock. Close and shutdown close every affected gate before joining producers
and delivery tasks. Receiver drop and producer exit also close the gate.

| State at the cutoff                                                              | What can happen afterwards                                                                                                        |
| -------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------- |
| A new request would start                                                        | The gate refuses it.                                                                                                              |
| One attempt is held and still connecting                                         | No further poll can hand it to a connection.                                                                                      |
| One held attempt was already handed to a connection                              | The connection may write it or the server may receive it later.                                                                   |
| Earlier attempts were handed over and abandoned at the 15-second header deadline | They may also arrive late, each from its own earlier attempt.                                                                     |
| A connection was already being established                                       | TCP or TLS setup can finish within the 10-second connect limit. Connection closure and retransmissions can still produce traffic. |

The cutoff bounds local dispatch. Server receipt times and connection activity
can extend beyond it. Synthetic tests track individual attempt identities to
distinguish delayed receipts from new sends. This gate applies to Pod watches.
Standalone Pod lists and API server version reads remain caller-owned.

## Alternatives

- Reimplement resource-version handling and 410 recovery: rejected because
  kube's supported watcher already owns Kubernetes list-watch semantics.
- Poll repeated lists: rejected because polling can miss intermediate changes
  and does not provide the planned event flow-control contract.
- Treat successful Tauri channel send as consumption: rejected because it does
  not prove the renderer applied the event. Explicit acknowledgement bounds
  outstanding renderer work.

## Consequences

The backend retains the complete current and staged projections within a
session-wide projection budget, while per-subscription queues are independently
bounded. Slow consumers stop and resynchronize instead of accumulating events.
Old visible data is marked stale while a replacement generation is assembled.
The channel and acknowledgement contract is more involved than fire-and-forget
delivery, but it exposes consumer failure and has an explicit cleanup owner.

The renderer registry coalesces identical query keys into one native
subscription, keeps one bounded complete snapshot cache by reference, and
releases that subscription only after its final owner leaves. It assigns an
internal sequence per renderer owner while checking the shared IPC source
sequence before fanout; those internal events do not cross IPC.

The watch transport uses a Tower service deadline through response headers and
a streaming body wrapper that caps each watch line before the kube decoder
receives it. It bounds input chunks to 64 KiB while preserving the server's
quiet-stream lifetime. These limits are verified with deterministic synthetic
tests and recorded with per-case cleanup observations in the
[F4 resource-baseline matrix](../verification/kubernetes-watch-resource-baseline.md).

## Verification

Rust synthetic tests cover initial snapshots, 410 relists, exhausted retry and
relist budgets, UID updates/deletion, cancellation, admission, exact
acknowledgement validation, bounded response headers, quiet response bodies,
and pre-decode event size rejection. Renderer tests cover shared consumer
ownership, late snapshot replay, source sequence gaps, and namespace
replacement. Scripted transport tests cover cancellation ordering and identify
late receipts by their earlier handoffs. A loopback TLS test verifies attempt
identity through the production watch stack. The integrated uncertainty
callback in [#39](https://github.com/agiledevel/bronzepilot/issues/39) still needs
its own verification. The native WebKitGTK suite exercises ordered channel delivery,
closed-consumer timeout, session close, and active-watch shutdown cleanup
through Tauri IPC. The live Kubernetes 1.36 interruption and resumed-UID case
is recorded in the [watch resource baseline](../verification/kubernetes-watch-resource-baseline.md).
F4 acceptance evidence is complete on Linux; the 1.35/1.37 version matrix
remains in F5.
