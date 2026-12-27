# Talos fixture runbook

The procedure for one session on the disposable Talos fixture. The [allowlist](talos-c4-disposable.md) is the authority for what may touch the fixture and the host. **If a command here differs from the allowlist, the allowlist wins**; fix this file in the same change. The allowlist also keeps accounts of early failed attempts with "do not retry" statements; its later remediation and restoration sections supersede those.

Record the session on the active issue, and accepted results in the matching file under `docs/verification/`.

## What the fixture is

| Field                 | Value                                                                     |
| --------------------- | ------------------------------------------------------------------------- |
| Fixture ID            | `bronzepilot-c4` (the only ID the harness accepts)                        |
| Provisioner           | Local QEMU through the pinned `talosctl` v1.14.9                          |
| Talos / Kubernetes    | v1.14.9 / v1.36.8                                                         |
| Topology              | 3 control planes and 1 worker                                             |
| Network               | `10.79.0.0/24` on bridge `talos6a747b9b`, gateway `10.79.0.1`             |
| Talos API endpoints   | `10.79.0.2`, `10.79.0.3`, `10.79.0.4` (control planes)                    |
| Nodes                 | `10.79.0.2` to `10.79.0.5`; the worker `10.79.0.5` is not an API endpoint |
| Unassigned address    | `10.79.0.250`, used only by failure cases                                 |
| Kubernetes API        | `https://10.79.0.1:6443` on the 2026-10-12 run; confirm it each time      |
| State and credentials | Everything under `/tmp/tpc4`, removed at the end of the session           |
| Manifest              | [`tests/fixtures/talos-c4.json`](../../../tests/fixtures/talos-c4.json)   |

The fixture holds only synthetic credentials that Talos generates. It is created and destroyed inside one session. Nothing is left running between sessions.

The checked manifest's `kubernetes.certificateAuthoritySha256` is inherited from the previous fixture and unusable for the renamed fixture. Live qualification requires [TP02b (#15)](https://github.com/agiledevel/bronzepilot/issues/15) to record the new fixture's CA fingerprint before any Kubernetes request. See [step 6](#step-6-run-the-baseline-harnesses).

## Rules

- Touch only this fixture. Never contact, inspect, or change any other Docker, libvirt, Talos, or Kubernetes cluster, including the owner's `Win11 Jump` virtual machine.
- Change host firewall and network configuration only by the remediation block below, and remove it before the session ends. The F4 allowlist also permits one exact fixture-endpoint TCP socket reset as a live watch interruption; it leaves host configuration unchanged.
- For TP02b, issue the two role-scoped client configurations and run the four read and stream cases. The later rows that qualify worker reboot and worker QEMU `SIGSTOP` or `SIGCONT` use the separate F1 scope.
- Kubernetes actions are authorized only once the allowlist names them.
- **Never let `talosctl` load the host's ambient configuration.** The host has an owner configuration at `~/.talos/config` whose contexts point at owner clusters. Set the guard in step 1 before any `talosctl` command, and give every command that contacts a server an explicit `--talosconfig /tmp/tpc4/...` file. The commands without that flag are the local `version --client` and `config contexts` checks, plus `cluster create` and `cluster destroy` in the forms below. Unset ambient `KUBECONFIG` before bootstrap.
- **Amend the allowlist before an action it does not yet authorize, never afterwards.**
- If any step is denied by the session's permission policy, stop, restore what you have changed, and record it. Do not work around a denial.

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
