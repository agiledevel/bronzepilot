# 0028 Contained C4 socket authority

The owner approved this change to the TP02b fixture procedure. Launch remains
held. See the [bounded F4 plan](https://github.com/agiledevel/bronzepilot/issues/15#issuecomment-8117490092)
and [fixture allowlist](../verification/fixtures/talos-c4-disposable.md#tp02b-one-session-contained-amendment).

## Context and decision

F4 interrupts one allowlisted Kubernetes watch to observe recovery and delivery
of the resumed Pod UID. The sealed harness uses `no_new_privs` and `nosuid`.
The supervisor alone owns the authority to inspect and reset established TCP
sockets to `10.79.0.1:6443` inside the fixture's private network namespace.
The [runbook](../verification/fixtures/runbook.md) pins the two direct `ss`
vectors and the existing CA, ownership, runtime and cleanup gates.

Use a fixed private Unix connection, with one inspect, one positive commit
and one terminal outcome. Both sides record and flush the exact same count.
The helper checks the independently captured report, exact one-use receipt
and timely request EOF before it consumes the receipt and journals intent.
Before dispatch the helper rechecks peer and process identity, invocation,
phase, namespace, route, provenance, isolation, exclusivity and cancellation.
Each endpoint enforces absolute deadlines. The harness conservatively measures
the receipt bound from inspection start since the receipt carries no completion
timestamp. The helper independently measures from observed inspection completion.

## Alternatives and consequences

In-fixture sudo would require lifting harness restrictions. An elevated harness
or a general executor would extend authority beyond the two approved commands.
The dedicated helper leaves those restrictions in place and keeps the accepted
race between inspection and reset. The recorded count establishes neither
socket ownership nor how many sockets were reset.

An unproved inspection or reset latches unresolved for both the run and its
cleanup. The harness stops requests and retains its ownership ledger privately.
It cuts off the named reader once and reports `Closed` or `Unproved` and a join
overdue after five seconds to a one-way supervisor sink independent of stderr.
The same join remains owned beyond that threshold. Missing evidence requires
supervisor escalation. The exchange is never replayed.

## Verification and release hold

F4.1–4 use frozen in-memory controls for inspection and settlement, dispatch
scope, absolute write and EOF guards, and evidence loss with blocked stderr.
D5 exercises the fixed argument vectors with synthetic identities. These are
candidate checks for the harness and helper gate.

F4.5 remains a separate deployment gate. It must prove actual peer and
executable bindings, one-way descriptor ownership, reserved space for two
records of at most 96 bytes, independently drained cutoff and overdue evidence,
and supervisor escalation for early EOF or missing records. The helper must
observe cancellation or loss before interpreting an implicit close as a
qualified EOF. Also prove bounded intent, runner recovery, descriptor teardown
and isolation. This requires review of the exact private adapter and inert
stand-ins before any launch. The R5 rehearsal passed and is spent. The one
cluster attempt remains unused and held. The CA and live qualification evidence
have no new measurements in this change.
