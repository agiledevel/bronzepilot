# 0023: Give each cluster its own workspace and tabs

Date: 2026-12-26. Status: accepted by the owner. Changes the tab rule in the [design](../design.md#desktop-shell-layout). Not implemented yet; [M2.2](../milestone-2.md#m22--add-cluster-selection-namespace-scope-and-per-cluster-tabs) delivers it.

## Context

The design let tabs from several clusters stand side by side while a global switcher and the status bar named one cluster. A tab could then belong to a different cluster than the one shown around it. For a tool that will restart, upgrade and reset nodes, that is a direct path to acting on the wrong cluster.

## Decision

- Each connected cluster has one workspace with its own tabs, active view and namespace.
- The cluster switcher changes the whole workspace. Every visible tab belongs to the cluster in the status bar.
- Switching never retargets, closes or merges tabs. Returning to a cluster restores its workspace.
- A hidden workspace stops its view watches and log follows, as leaving a view does. Work owned by the shell, such as an operation or a port forward, continues, and the activity panel names its cluster.
- A deleted profile closes its workspace after its sessions end.

## Alternatives

- **Mixed tabs, each labelled with its cluster.** This makes comparing two clusters easier, but the safety of every action depends on reading a label. Rejected.
- **One window per cluster.** This separates clusters most clearly, but needs several windows sharing one backend owner for sessions, locks and settings. It can be added later without changing this decision.

## Consequences

Comparing two clusters means switching between them. Routes, cached queries and restored tabs carry the profile ID. Tabs still show no cluster name of their own, so the switcher and status bar must never be truncated before other text.

## Verification

M2.2 tests two clusters with identical resource names: switching shows only the selected cluster's tabs, a late response for the hidden cluster changes nothing visible, and returning restores the tabs, the namespace and the focus position.
