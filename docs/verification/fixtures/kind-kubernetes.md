**No action is authorized by this document.**

# Dormant kind Kubernetes fixture candidates

TP04a checks the three exact YAML files offline. The launcher and the ignored
Rust test accept only the checked Talos C4 manifest. The kind profiles are
available only to synthetic tests. All live qualification stays pending under
[TP04b](../../implementation-plan.md#tp04b--qualify-the-kubernetes-versions-live).

## Candidate pins

The candidate pins were recorded on 2026-12-27. Image and tool bytes are
unverified. [kind v0.33.0 release](https://github.com/kubernetes-sigs/kind/releases/tag/v0.33.0)

| Profile            | Node image             | Image index SHA-256                                                | API endpoint              |
| ------------------ | ---------------------- | ------------------------------------------------------------------ | ------------------------- |
| `bronzepilot-k135` | `kindest/node:v1.35.8` | `07b2536e30b803ed61d1677a79df6115f798ce64c80f9e22f6ed45afd09323c0` | `https://127.0.0.1:16435` |
| `bronzepilot-k136` | `kindest/node:v1.36.4` | `099e049362a1526b2db71494e1947aae99bd16290d7c895f2b7ea312e3cbfaed` | `https://127.0.0.1:16436` |
| `bronzepilot-k137` | `kindest/node:v1.37.0` | `a1ed56cfb0e7b93589bdf97c8cd566405a265939e3620fc4f5de89adff580ae5` | `https://127.0.0.1:16437` |

The context, cluster, and user names are each `kind-<profile>`. The
`kind-linux-amd64` candidate is 10,530,942 bytes with SHA-256
`aee6151561422756b764a4ae28e7f44cda5af5a9eead3cc9985112b1de8d8e0d`.
C4 stays pinned to Kubernetes v1.36.8.

## Later manual path, not cleared

A later, separately approved 1.36 run would start with independent verification
of the node, CA, endpoint, and API version. The operator would import a
session-only credential, list Pods in Workloads, and watch one Pod named in
that fixture's allowlist. The visible name, phase, and readiness would be
compared with evidence from the node. The table has no UID column, and
`Pending` may be too brief to observe. The run leaves `kube-proxy` alone.

A separate decision must establish the exact fixture and permitted actions,
including the following boundaries. C4 authority applies only to C4.

- Establish exclusive disposable use and account for privileged node
  containers, host module mounts, device access, and privileged network
  effects. [kind node provider](https://github.com/kubernetes-sigs/kind/blob/v0.33.0/pkg/cluster/internal/providers/docker/provision.go)
- Isolate provider and proxy configuration. Stop on network-name collisions
  or any required firewall, zone, or bridge change. [kind network provider](https://github.com/kubernetes-sigs/kind/blob/v0.33.0/pkg/cluster/internal/providers/docker/network.go)
- Identify the owned containers, anonymous volume, network, files, and
  firewall state, and establish recovery after partial setup. Verify which
  sysctl changes reach the host. [kubelet container manager](https://github.com/kubernetes/kubernetes/blob/v1.36.4/pkg/kubelet/cm/container_manager_linux.go)
- Verify that the exact client's key type imports and opens a session. The
  synthetic admission checks do not qualify a kubeadm-issued RSA client key.
