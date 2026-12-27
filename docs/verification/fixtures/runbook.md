# Talos fixture runbook

The procedure for one session on the disposable Talos fixture. The [allowlist](talos-c4-disposable.md) is the authority for what may touch the fixture and the host. **If a command here differs from the allowlist, the allowlist wins**; fix this file in the same change. For TP02b use the [contained specification](#contained-tp02b-sealed-session). The historical steps preserve the earlier host procedure.

Record the session on the active issue, and accepted results in the matching file under `docs/verification/`.

## What the fixture is

| Field                 | Value                                                                                   |
| --------------------- | --------------------------------------------------------------------------------------- |
| Fixture ID            | `bronzepilot-c4` (the only ID the harness accepts)                                      |
| Provisioner           | Local QEMU through the pinned `talosctl` v1.14.9                                        |
| Talos / Kubernetes    | v1.14.9 / v1.36.8                                                                       |
| Topology              | 3 control planes and 1 worker                                                           |
| Network               | `10.79.0.0/24` on bridge `talos6a747b9b`, gateway `10.79.0.1`                           |
| Talos API endpoints   | `10.79.0.2`, `10.79.0.3`, `10.79.0.4` (control planes)                                  |
| Nodes                 | `10.79.0.2` to `10.79.0.5`; the worker `10.79.0.5` is outside the harness endpoint list |
| Unassigned address    | `10.79.0.250`, used only by failure cases                                               |
| Kubernetes API        | `https://10.79.0.1:6443` on the 2026-10-12 run; confirm it each time                    |
| State and credentials | TP02b uses `/var/tmp/tpc4`, removed after proven restoration                            |
| Manifest              | [`tests/fixtures/talos-c4.json`](../../../tests/fixtures/talos-c4.json)                 |

The fixture holds only synthetic credentials that Talos generates. It is created and destroyed inside one session. Nothing is left running between sessions.

The checked manifest's `kubernetes.certificateAuthoritySha256` is inherited from the previous fixture and unusable for the renamed fixture. Live qualification requires [TP02b (#15)](https://github.com/agiledevel/bronzepilot/issues/15) to record the new fixture's CA fingerprint before any Kubernetes request. See the [contained TP02b sequence](#contained-tp02b-sealed-session).

## Rules

- Touch only this fixture. Never contact, inspect, or change any other Docker, libvirt, Talos, or Kubernetes cluster, including the owner's `Win11 Jump` virtual machine.
- For TP02b, keep all bridge, firewall and socket operations inside the private network namespace. The historical procedure below records prior host actions.
- For TP02b, issue the two role-scoped client configurations and run the four read and stream cases. The later rows that qualify worker reboot and worker QEMU `SIGSTOP` or `SIGCONT` use the separate F1 scope.
- Kubernetes actions are authorized only once the allowlist names them.
- **Never let `talosctl` load the host's ambient configuration.** The host has an owner configuration at `~/.talos/config` whose contexts point at owner clusters. Set the existing empty guard before the first `talosctl` command. Use an explicit fixture Talos configuration for every server request, including the guard for the approved maintenance applies. Clear ambient `KUBECONFIG` before bootstrap.
- **Amend the allowlist before an action it does not yet authorize, never afterwards.**
- If any step is denied by the session's permission policy, stop, restore what you have changed, and record it. Do not work around a denial.

## Contained TP02b sealed session

**Launch held.** Use this one-session specification only after the
[contained allowlist’s review and clearance gates](talos-c4-disposable.md#tp02b-one-session-contained-amendment)
pass. Steps 0–7 below describe the earlier host route. For TP02b, perform all
fixture operations inside the private namespaces. The historical VPN and
firewall remediation and host cleanup never serve as fallback.

The independently reviewed and separately dispatched R5 guest-free rehearsal
passed. That rehearsal authorization is spent. The cluster attempt is unused
and held pending independent review of the exact supervisor, containment,
cleanup and F4.5 deployment evidence.

For reviewed fixture actions, the owner permits only automatic loading of
required, already-installed, signed kernel modules. Verify the need and signed
installed inputs, including `sch_ingress`, `cls_u32`, `act_mirred`,
`cls_matchall` and `nft_meta_bridge` if used by the reviewed path. Modules
loaded by the kernel may remain until reboot. Module installation, manual
loading and forced unloading are outside scope.

1. Reserve the fixture through restoration. Before any mutation, verify the
   reviewed source, QEMU 11.1.3 and the exact binary, library, ROM and OVMF
   inputs, KVM, capacity and fixture-root absence. Establish the reviewed
   supervisor, private mount propagation and PID 1 reaping. Bring up the
   default-deny private firewall before traffic. Keep host control sockets,
   credentials, inherited network descriptors and the host network outside
   the fixture. Verify the effective rules after CNI activity.
2. Stage only independently verified inputs. The official v1.14.9
   `metal-amd64.iso` is 365,244,416 bytes with SHA-256
   `925a5a76633d9012f80a35d031c1a3dc0ac5fd106e8b21adc9c5ea9b36edb6aa`.
   The `talosctl-cni-bundle-amd64.tar.gz` is 5,811,273 bytes with SHA-256
   `57d2219c5c8c3c8e6abd42901a2d57fe45d42cd29500b8d8134cd7bf7fe496ad`.
   Verify staged copies and allow only regular `bridge`, `firewall`,
   `static`, and `tc-redirect-tap` archive members. Reject links, duplicates,
   traversal and expansion over 64 MiB. Keep the 11-image registry private,
   read-only for guest delivery, capped at 1 GiB including overhead, and
   unable to fetch upstream. Prove that the pinned images remain available
   through install and restart. [Official Talos release](https://github.com/siderolabs/talos/releases/tag/v1.14.9)
3. Exclusively create `R=/var/tmp/tpc4` and record its owner, inode, device
   and mount identity. Before invoking the verified CLI, set
   `TALOSCONFIG="$R/guard/talosconfig"` to the existing empty guard,
   `TALOS_HOME="$R/talos-home"` and `TMPDIR="$R/tmp"`. Clear ambient
   Kubernetes selection and other configuration overrides. Use `umask 077`
   and the owned root as the working directory. Keep only the four explicitly
   authorized fixture credential files, mode 0600.
4. With the uplink absent, run the exact supervised `create dev` vector in
   the [TP02b plan](https://github.com/agiledevel/bronzepilot/issues/15#issuecomment-8117490092).
   Use the staged ISO and explicit CNI paths, an empty CNI bundle URL,
   `--airgapped --with-cluster-discovery=false --kubeprism-port=7445` and
   `--skip-injecting-config=true --with-apply-config=false --wait=false --skip-kubeconfig=true`.
   Require no automatic apply, bootstrap, export or operator RPC. Before
   create, supply a fixture-only resolver view for the QEMU DNS forwarder.
   Prove containment for UDP and TCP DNS over both address families and
   reject ambient, external or self-referential upstreams.

   Use `--config-patch="@$R/sealed.yaml"` for the shared settings. Each
   `RegistryMirrorConfig` has one endpoint with `overridePath: false` and
   `skipFallback: true` on the mirror.

   | Mirror              | Sole private URL                 |
   | ------------------- | -------------------------------- |
   | `factory.talos.dev` | `https://10.79.0.1:5000/factory` |
   | `ghcr.io`           | `https://10.79.0.1:5000/ghcr`    |
   | `registry.k8s.io`   | `https://10.79.0.1:5000/k8s`     |

   Serve the resolver's appended `/v2` paths. Require the fixture registry
   CA in `RegistryTLSConfig` for `10.79.0.1:5000` and guest-only
   `TrustedRootsConfig`, with TLS verification enabled and the certificate
   IP SAN matching `10.79.0.1`. Set `TimeSyncConfig` to use only the private
   time service at `10.79.0.1`, with no timeout fallback. Pin the installer
   to the selected amd64 image
   `factory.talos.dev/metal-installer/376567988ad370138ad8b2698212367b8edcb69b5fd68c80be1f2ec7d603b4ba@sha256:dd83f0d347dc1112cc396cd1307fed051422eb98cb0571fe7b52d9a4c607dbe1`.
   Require `provisioning.wipe: false` and a held disk selector of `"false"`
   in the effective `UnattendedInstallConfig`.

   Use `--config-patch-worker="@$R/worker-endpoint.yaml"` with this
   worker-only document:

   ```yaml
   apiVersion: v1alpha1
   kind: KubeClusterConfig
   clusterName: bronzepilot-c4
   endpoint: https://10.79.0.2:6443
   ```

   Compare the rendered worker configuration with its unpatched version.
   Require the endpoint to be the sole semantic change. Preserve the cluster
   name, credentials, CA material, tokens, role and shared settings. Keep the
   control-plane cluster endpoints, service-account issuer, exported
   kubeconfig server and Kubernetes manifest and harness endpoint at
   `https://10.79.0.1:6443`. Preserve the Talos admin endpoint list.

   The worker has a single-node startup dependency. Talos derives the
   `trustd` destination from the worker endpoint, so certificate issuance
   requires `10.79.0.2:50001` and initial Kubernetes access requires
   `10.79.0.2:6443`. Keep KubePrism at `127.0.0.1:7445` on each guest,
   starting with `.2:6443` as its worker upstream. KubePrism does not proxy
   `trustd`, and the gateway forwards only 6443. Stop if `.2` is unavailable
   or unverified. [Talos static endpoint controller](https://github.com/siderolabs/talos/blob/v1.14.9/internal/app/machined/pkg/controllers/k8s/static_endpoint.go#L72-L100)

   Confirm four owned KVM guests, two CPUs, 2 GiB RAM and one sparse 10 GiB
   disk each. Check the verified ISO attachment and complete provider state.
   Require the private bridge to appear within 120 s and create to finish
   within 10 min.

5. Before any maintenance RPC, verify each owned QEMU, disk and NIC MAC
   against its unique lease, address and current interface on the approved
   bridge. Check the caller namespace, bridge ifindex, interface master,
   connected route and source `10.79.0.1` for `.2` through `.5`. Require
   sealed image delivery, local trust, disabled external discovery and no
   external IPv4, IPv6 or DNS path. Reject alternate fixture routes, including
   the unreachable-target case outside the private bridge.
6. Apply `controlplane.yaml` once each to `.2`, `.3` and `.4`, in that
   order, with the explicit empty guard and single-node maintenance vectors
   in the plan. Leave `.5` in maintenance. Recheck full ownership and
   containment immediately before each apply, journal the dispatch, bound it
   to 30 s, and require confirmed success.

   Before releasing installation on each control plane, verify its direct
   authenticated Talos identity, pending selector, single blank
   `/dev/vda`, named private registry trust and resolver, local time exchange,
   synchronized time and certificate validity. Journal and run the
   authenticated selector-only release once per node when authorized,
   changing the match from `"false"` to `disk.dev_path == "/dev/vda"` as in
   the plan. Restrict install-time content to the pinned installer. After
   reboot require a new boot identity, rebind the guest and recheck time and
   trust before normal content. Authenticate the three control planes
   directly with each IP as both endpoint and target, verifying v1.14.9,
   role-appropriate MachineStatus and bootstrap readiness. Allow 5 min total
   for control-plane readiness and 10 s per read.

   Recheck `.2` and journal one bootstrap on `.2`, bounded to 30 s. After
   confirmed bootstrap, verify `.2` as the worker's startup target, recheck
   `.5` ownership and apply `worker.yaml` once using the same guarded
   single-node maintenance method. Follow the same authenticated
   trust-and-time gate and once-only installation release for `.5`, with
   post-reboot rebinding. Authenticate all four nodes directly for v1.14.9
   and MachineStatus using each verified IP as both endpoint and target
   within 120 s total and 10 s per read.

   Only after those checks, export once by Talos RPC on `.2` using
   `kubeconfig "$R/kubeconfig" --merge=false` within 30 s. Require the
   destination to be absent, including symlinks. Stop on any uncertainty.
   No retries or fallback.

7. Locally require `admin@bronzepilot-c4`, `https://10.79.0.1:6443`, nonempty
   canonical inline CA data and inline client authentication. Reject ambient
   credentials, proxy and insecure overrides. Hash decoded CA bytes and
   permit only the fingerprint field to change in the later live manifest
   update. Read the result back and rebuild the Kubernetes harness to embed
   it. Issue the two approved role identities and run the four Talos
   baseline cases. The Kubernetes harness alone makes the first operator-side
   request to `/version` before setup. Require v1.36.8, the 201-Pod list,
   recovered watch, resumed UID and UID-guarded cleanup.
8. Keep both F4 operations inside the fixture namespace. The supervisor-owned
   helper alone selects the verified `/usr/sbin/ss` and these two argument
   vectors, with closed stdin, fixed environment and verified loader closure.

   ```text
   -H -nt state established dst 10.79.0.1 dport = :6443
   -K state established dst 10.79.0.1 dport = :6443
   ```

   Keep the harness unprivileged. Arm one connection tied to the approved
   run, invocation, peer identities, watch phase and proven fixture. Refuse
   substitution, conflicting routes or lost ownership. Inspect once. The
   helper counts nonblank, nonheader rows and records and flushes the decimal
   count, including zero. The harness must flush the same count and the
   supervisor must independently capture that exact report. Zero, mismatch or
   incomplete evidence prevents reset. Require the exact positive one-use
   commit and timely EOF with no extra bytes. Recheck authority and deadline,
   durably journal the consumed intent, then recheck again before dispatch.
   Resume the watch only after a complete authenticated success and response
   EOF. The accepted race leaves the number of sockets reset unproved.

   Keep 10 s for each operation including transport and output, 64 KiB
   aggregate capture, 5 s reap, a receipt of at most 5 s from inspection
   completion and settlement of at most 5 s from consumption. The harness
   uses the earlier inspection-start deadline to avoid renewing a delayed
   receipt. Keep the earliest owned and session limits and enforce them at
   each commit write, shutdown and helper dispatch. An implicit close is also subject
   to independent helper EOF, deadline and cancellation checks. On unproved
   inspection or reset settlement, stop all harness Kubernetes requests,
   preserve the owned-object ledger, cancel the named reader once and retain
   its original join. Deliver the cutoff and a five-second overdue record
   through reserved supervisor-owned one-way evidence independent of stderr.
   Escalate missing evidence without abandoning the join or replaying the
   exchange. See [F4 authority and verification](../../decisions/0028-contained-c4-socket-authority.md).

9. Stop new work by minute 60 and enforce the 75-minute session budget.
   On failure or cancellation, preserve isolation, stop dispatch and settle
   owned writers. TERM the proven operation and allow 15 s, then terminate
   only proven survivors and bound reaping to 15 s. With complete validated
   state, destroy the named fixture once inside its namespaces within 120 s,
   omitting `--force`. With incomplete state, exercise only reviewed
   ownership-specific recovery. Keep independent safe cleanup going.
   Confirm that all owned processes, including PID 1 and the registry,
   exited and were reaped. Release private namespace pins and mounts deepest
   first, close handles and remove the verified root last. Require no
   surviving holders, propagated mounts or host network and firewall changes.
   Retain the recovery record and reservation on ambiguity.

### Earlier host procedure

The following steps retain the historical procedure and its anchors. They grant
no TP02b host or fixture actions.

## Step 0: the VPN route

The host routes `10.0.0.0/8` through a VPN interface, `tun0`. While the fixture bridge exists, its connected `/24` route takes precedence, so the host reaches the fixture instead of any VPN host in `10.79.0.0/24`. The owner accepted this indefinitely on 2026-10-12. Do not ask again.

Two things still apply. Never contact a VPN host in that range as part of fixture work. And at the end of the session, `ip route get 10.79.0.2` must match the baseline again, which shows the shadowing ended with the bridge.

## Step 1: tools

1. Set the ambient-configuration guard first, because the next step already runs `talosctl`. Set it in the shell that runs every later `talosctl` command, and keep it set for the whole session:

   ```sh
   mkdir -p "$SCRATCH/talos-guard"
   (umask 077; printf 'context: ""\ncontexts: {}\n' > "$SCRATCH/talos-guard/talosconfig")
   export TALOSCONFIG="$SCRATCH/talos-guard/talosconfig"
   ```

   `$SCRATCH` is your session's scratch directory, outside the repository.

2. Provision the pinned toolchain in the assigned worktree with `node scripts/dev-toolchain.ts`. It checks the digest of `talosctl` and prints its absolute path. Use exactly that binary for the whole session, never one from another checkout:

   ```sh
   export TALOSCTL="/absolute/path/printed/by/the/script"
   ```

3. Confirm it with `"$TALOSCTL" version --client`, which must report v1.14.9, and check that its SHA-256 matches the `talosctl-linux-amd64` entry in the v1.14.9 release's `sha256sum.txt`. The published v1.14.9 value is `08a909d44f01b9e808734cef4d06c8968b98c4518af2a26f98bcbd21c7e112f8`; verify it against the release. **Never run `talosctl version` without `--client` here.** Without it the command also asks a server for its version, and on 2026-10-13 that loaded the ambient configuration and contacted the owner's node `10.0.10.79`.
4. Check the guard with `"$TALOSCTL" config contexts`. It reads only the local file and must print the header row and nothing else. If it prints any context, the guard is not in effect: stop, and do not run another `talosctl` command.

   The guard file must exist. With `talosctl` v1.14.2, a `TALOSCONFIG` that names a missing file is ignored and the ambient `~/.talos/config` is loaded instead; this was observed on 2026-10-13. For the same reason, do not point the guard at `/tmp/tpc4/talosconfig`, which does not exist until step 4. With the guard set, a server command that lacks `--talosconfig` fails with `failed to determine endpoints` and contacts nothing.

   Do not pass `--talosconfig` a path that provisioning has not written yet. `talosctl` creates an empty configuration at a missing explicit path, and a stray file under `/tmp/tpc4` causes the `-1` context suffix described in step 4.

## Step 2: baseline before provisioning

Capture the host state and keep it in your scratch directory. You will compare against it at the end.

```sh
firewall-cmd --get-default-zone
firewall-cmd --get-zones
firewall-cmd --get-active-zones
sudo -n iptables -S FORWARD
sudo -n iptables -t nat -S POSTROUTING
ip -br link
ip -br addr
ip route get 10.79.0.2
pgrep -a qemu-system
ls -d /tmp/tpc4 /tmp/bronzepilot-c4
```

Before you continue, all of these must hold:

- no `qemu-system` process;
- no `talos*` bridge and no interface holding a `10.79.0.x` address;
- no rule mentioning `10.79.0` in either `iptables` listing;
- no zone named `bronzepilot-c4`;
- `/tmp/tpc4` and `/tmp/bronzepilot-c4` do not exist.

If any check fails, stop and record the conflict before provisioning. Restoration applies to resources created by this session.

On 2026-10-12 the zone list was `block dmz docker drop external home internal libvirt libvirt-routed nm-shared public trusted work`, with default `public`. Compare against your own baseline, not against this line.

## Step 3: host remediation

The guests need DHCP and forwarded egress, which the host's default firewall zone does not allow. Create the fixture-scoped zone first:

```sh
sudo -n firewall-cmd --permanent --new-zone=bronzepilot-c4
sudo -n firewall-cmd --permanent --zone=bronzepilot-c4 --add-service=dhcp
sudo -n firewall-cmd --permanent --zone=bronzepilot-c4 --add-forward
sudo -n firewall-cmd --permanent --zone=bronzepilot-c4 --add-masquerade
sudo -n firewall-cmd --permanent --zone=bronzepilot-c4 --set-target=ACCEPT
sudo -n firewall-cmd --reload
```

The bridge and its guest interfaces do not exist until provisioning starts. The remaining remediation is applied in step 4, as they appear.

## Step 4: provision

Start from an empty state root. A leftover config file makes `talosctl` rename the new context with a `-1` suffix, which then fails the harness identity check.

```sh
sudo -n mkdir -p /tmp/tpc4
sudo -n -E sh -c 'umask 077; cd /tmp/tpc4; \
  TALOSCONFIG=/tmp/tpc4/talosconfig \
  KUBECONFIG=/tmp/tpc4/kubeconfig \
  "$1" \
    --state /tmp/tpc4/state \
    cluster create qemu \
    --name bronzepilot-c4 \
    --cidr 10.79.0.0/24 \
    --talos-version v1.14.9 \
    --kubernetes-version v1.36.8 \
    --controlplanes 3 \
    --workers 1 \
    --presets iso \
    --talosconfig-destination /tmp/tpc4/talosconfig' sh "$TALOSCTL"
```

This command uses the ISO preset for the pinned Talos version. Record the ISO identity and digest. Run it in the background and complete remediation as the interfaces appear. If the bridge name differs from the allowlist, bind nothing, add no rules, and go to step 7:

1. Wait for the bridge `talos6a747b9b` to exist (`ip -br link show talos6a747b9b`).
2. Bind the bridge and each guest interface attached to it to the fixture zone. List the attached interfaces with `ip -br link show master talos6a747b9b`, then for the bridge and each one:

   ```sh
   sudo -n firewall-cmd --zone=bronzepilot-c4 --change-interface="$INTERFACE"
   ```

   Bind only interfaces attached to this bridge. The host also has Docker bridges with their own `veth` interfaces; never touch those.

3. Open the legacy `iptables` forwarding path for the fixture only:

   ```sh
   sudo -n iptables -I FORWARD -o talos6a747b9b -m conntrack --ctstate RELATED,ESTABLISHED -j ACCEPT
   sudo -n iptables -I FORWARD -i talos6a747b9b -j ACCEPT
   sudo -n iptables -I FORWARD -s 10.79.0.0/24 ! -o talos6a747b9b -j ACCEPT
   sudo -n iptables -I FORWARD -d 10.79.0.0/24 ! -i talos6a747b9b -j ACCEPT
   sudo -n iptables -t nat -A POSTROUTING -s 10.79.0.0/24 ! -o talos6a747b9b -j MASQUERADE
   ```

If `cluster create` times out on its own bootstrap wait while etcd is still starting, the fixture is healthy but unbootstrapped. Complete it once with:

```sh
sudo -n -E "$TALOSCTL" \
  --talosconfig /tmp/tpc4/talosconfig --nodes 10.79.0.2 bootstrap
```

and wait until `get members` lists the worker. Record that you needed this fallback.

## Step 5: identities and verification before any test

1. Issue the reader and denied client configurations from the admin one:

   ```sh
   sudo -n -E "$TALOSCTL" \
     --talosconfig /tmp/tpc4/talosconfig --nodes 10.79.0.2 \
     config new /tmp/tpc4/talosconfig.reader --roles os:reader --crt-ttl 24h
   sudo -n -E "$TALOSCTL" \
     --talosconfig /tmp/tpc4/talosconfig --nodes 10.79.0.2 \
     config new /tmp/tpc4/talosconfig.etcdbackup --roles os:etcd:backup --crt-ttl 24h
   ```

   This signs client certificates and changes nothing on the cluster.

2. The Talos configs and generated Kubernetes admin kubeconfig are created by root. The test harness runs as your user and must read them. Change ownership of exactly `/tmp/tpc4/talosconfig`, `/tmp/tpc4/talosconfig.reader`, `/tmp/tpc4/talosconfig.etcdbackup`, and `/tmp/tpc4/kubeconfig` to the harness user, keeping each file at mode 600. The fixture allowlist authorizes those exact file ownership changes; do not change directory or other credential permissions.
3. Give each of the three contexts the node list. This edits only the client's target selection:

   ```sh
   for config in talosconfig talosconfig.reader talosconfig.etcdbackup; do
     "$TALOSCTL" --talosconfig "/tmp/tpc4/$config" \
       config node 10.79.0.2 10.79.0.3 10.79.0.4 10.79.0.5
   done
   ```

4. Verify, and record:
   - the Talos version each node reports is v1.14.9. Read it only with the fixture's own configuration, after sub-step 2 has made that file readable:

     ```sh
     "$TALOSCTL" --talosconfig /tmp/tpc4/talosconfig \
       --nodes 10.79.0.2,10.79.0.3,10.79.0.4,10.79.0.5 version
     ```

     Every `NODE:` line in the output must be one of those four addresses. Any other address means the wrong configuration was loaded: stop, and go to step 7;

   - the Kubernetes server version is v1.36.8. `pnpm kubernetes:fixture` reads it from the fixture API as its first request; do not read it any other way;
   - the context names are `bronzepilot-c4`, `reader@bronzepilot-c4`, and `etcd:backup@bronzepilot-c4`;
   - all Talos contexts have endpoints `10.79.0.2`, `10.79.0.3`, `10.79.0.4` and nodes `10.79.0.2` through `10.79.0.5`, in that order. The read-and-stream case probes the control plane at `10.79.0.2` first and the worker at `10.79.0.5` separately. The negative endpoint is `10.79.0.250`.

   If anything differs from the manifest, stop. Do not edit the manifest to match an unexpected fixture without understanding why it differs.

## Step 6: run the baseline harnesses

```sh
pnpm talos:fixture -- --suite baseline --manifest tests/fixtures/talos-c4.json \
  --talosconfig /tmp/tpc4/talosconfig \
  --reader-talosconfig /tmp/tpc4/talosconfig.reader \
  --denied-talosconfig /tmp/tpc4/talosconfig.etcdbackup \
  --talosctl "$TALOSCTL"
```

The script takes external Talos credential references and the checked manifest.
It builds the helper once, checks that each exact Rust test name is present, and
runs the four baseline cases serially: authenticated read and stream, reader
and denied identities, target and authority rejection, and endpoint failover.
The reader test checks that its leaf certificate carries only the `os:reader`
subject organization before probing. The launcher privately captures each
process's output, capped at 64 KiB per stream, and requires one successful
execution with the exact selected name per case. Save the launcher exit
status and sanitized summary in issue scratch.

Before Kubernetes dispatch, inspect the fixture kubeconfig locally. Require
the selected admin context `admin@bronzepilot-c4` and its selected cluster server
`https://10.79.0.1:6443`. Compute the SHA-256 of that cluster's decoded inline
CA data and set only `kubernetes.certificateAuthoritySha256` in the checked
manifest to that value. Keep the fixture files at mode 0600. The harness
verifies the file against the manifest and alone requests `/version` before
creating any resources.

Confirm and record the [exclusive C4 conditions](talos-c4-disposable.md#f3-and-f4-ownership-checks-and-exclusive-use)
before dispatch. Build the harness before timing the test. A test still
running ten minutes after it starts counts as interrupted. The elapsed time
alone does not establish process termination or cleanup. TP04a has scoped
synthetic evidence for the local stop and the reader gate closure. F4 socket
interruption remains on hold. The interval between those events remains
unproved, and a live run needs separate clearance.
[TP04a evidence boundaries](../../implementation-plan.md#tp04a--verify-fixture-guards-offline)

```sh
pnpm kubernetes:fixture -- --manifest tests/fixtures/talos-c4.json \
  --admin-kubeconfig /tmp/tpc4/kubeconfig
```

Record the 201-Pod list, watch recovery and resumed Pod UID, and namespace
absence after UID-guarded cleanup. The watch uses the exact scoped socket
count and reset in the allowlist. A status conflict leaves the namespace
for step 7.

After an unresolved command or overdue reader join, record the process and
the ledger's remaining object names with `cleanup unresolved`. Stop further
fixture commands and escalate immediately if the wrapper or a descendant
might still be active. A local reader join does not establish descendant exit
or restoration. Step 7 remains mandatory after confirmed termination, within
its existing authority. For any other failure or interruption, follow step 7
once the harness has ended.

## Step 7: destroy and restore

Do this at the end of every session, including one that failed or was interrupted.

1. Destroy only this fixture:

   ```sh
   sudo -n -E "$TALOSCTL" \
     --state /tmp/tpc4/state \
     cluster destroy --name bronzepilot-c4 --force
   ```

2. Remove each of the five `iptables` rules that this session actually added, using its `-D` counterpart. Then `sudo -n iptables -S FORWARD | grep -c 10.79.0` and the matching `nat` query must both print `0`.
3. Remove the zone: `sudo -n firewall-cmd --permanent --delete-zone=bronzepilot-c4`, then `sudo -n firewall-cmd --reload`.
4. Remove `/tmp/tpc4` and any `/tmp/bronzepilot-c4` directory, so no synthetic credential outlives the cluster.
5. Compare with the baseline from step 2. All of these must hold, and each goes into the record:
   - the zone list, default zone, and active zones equal the baseline;
   - both `10.79.0` rule counts are `0`;
   - no `qemu-system` process, no `talos*` bridge, no fixture interface, and no `10.79.0.x` address;
   - no fixture state or credential paths remain;
   - `ip route get 10.79.0.2` matches the baseline again.

If a restoration check fails, fix it before doing anything else, and record what was left and how you removed it.

## What to record

Every fixture session records: the baseline, the commands run, whether the bootstrap fallback was needed, the verified versions and identities, the ISO identity and digest, the harness result lines, and the restoration evidence. Never record credential content, certificate bodies, or raw resource payloads.
