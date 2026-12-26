# TP05 disposable Linux desktop fixtures

This allowlist applies to [TP05](../../implementation-plan.md#tp05--clean-linux-guests).
[TP05a](https://github.com/agiledevel/bronzepilot/issues/28) covers the offline
policy, pinned manifest and this procedure. [Issue #16](https://github.com/agiledevel/bronzepilot/issues/16)
tracks the host adapter, durable reservation release and live qualification.
Image acquisition, host preflight, media preparation and provisioning require
separate clearance.

| Fixture ID                     | Distribution     | Architecture | Permitted image provenance                                                |
| ------------------------------ | ---------------- | ------------ | ------------------------------------------------------------------------- |
| `bronzepilot-tp05-ubuntu-2204` | Ubuntu 22.04 LTS | x86_64       | Dated build and checksum from Ubuntu Cloud Images                         |
| `bronzepilot-tp05-fedora`      | Fedora 45        | x86_64       | Versioned Fedora Cloud image and checksum from the Fedora release service |

## Allowed actions when the live slice is cleared

- Reserve one guest at a time under `~/.cache/bronzepilot-scratch/16/`. Use
  `tp05-workspace` under that directory as the single persistent baseline for
  both guests. During separately cleared fixture setup, provide that directory
  with mode 0700, owned by the unprivileged fixture user. Require an existing
  canonical directory and check its device, inode and emptiness under the
  reservation before creating any run assets. Confirm
  that the KVM slot is free and the existing unprivileged Linux x86_64 host has
  the required tools and capacity. Observe the scoped process, listener,
  file and network baseline for restoration. Treat ambiguity as contention.
- Read authenticated official release metadata and checksums, and stream only
  the corresponding pinned HTTPS image into the reserved baseline workspace. Record
  exact build, architecture, URLs, UTC retrieval date, length, format and
  digest before launching. Verify a standalone qcow2 base and retain it
  read-only. Create a fresh qcow2 overlay and a read-only local seed per run.
- Start one foreground QEMU child with KVM, up to 2 vCPUs and 4 GiB RAM. Use
  exactly one user-mode NIC with `restrict=on` and private local control and
  status channels. Keep the virtual disk within 40 GiB. Install only the
  distribution desktop and probe runtime from verified read-only offline media
  inside the disposable overlay. Provision a non-root local desktop session and use its own
  D-Bus, display and Secret Service. Create, compare and remove one synthetic
  marker in that session and confirm its absence. Check for development tools
  and preinstalled Bronzepilot or its helper.
- Run one readiness probe per guest and exercise interruption of the owned
  runner with INT, followed by a repeat on a fresh overlay. Check the base
  digest and scoped baseline after each operation. Shut down and, if necessary,
  terminate and reap only the owned child. Close the private channels and
  remove only that run's recorded assets after exit is confirmed. Never remove
  the baseline directory. Verify the same empty directory before releasing the
  reservation.

Host privilege changes, installs, firewall, bridge and zone changes, incoming
port forwards, public listeners, shared host directories, ambient credentials
and access to existing guests, containers or clusters are outside this allowlist.
TP06 requires separate clearance for a combined run. Its Talos fixture starts
first and the desktop stops first.

## Evidence and recovery

The [image manifest](../../../tests/fixtures/linux-guests.json) pins Ubuntu
build `20261213` and Fedora Cloud Base `45-1.4`. On 2026-12-26 UTC, the
[Canonical detached signature](https://cloud-images.ubuntu.com/releases/jammy/release-20261213/SHA256SUMS.gpg)
and [Fedora clear-signed checksum](https://dl.fedoraproject.org/pub/fedora/linux/releases/45/Cloud/x86_64/images/Fedora-Cloud-45-1.4-x86_64-CHECKSUM)
verified against the distribution signing fingerprints. Official HTTPS HEAD
responses supplied the file lengths, which also match Fedora's signed size.
Image bytes and the backing chain still require verification at acquisition.
[Canonical signing guide](https://documentation.ubuntu.com/public-images/)
[Fedora signing keys](https://fedoraproject.org/security/)

The [offline lifecycle policy](../../../scripts/lib/linux-guests.ts) requires
successful child status and a complete session report bound to the selected
guest and this run's nonce. It checks the image length, SHA-256, exact URL and
empty backing chain after acquisition and again after overlay creation. The
60-minute work budget includes 20 minutes for acquisition, one minute each
for overlay creation and launch, 30 minutes for boot, and two minutes for proof.
Cleanup and release preparation share one separate two-minute deadline.

The policy preserves the first observed nonzero status, including interruption,
child exit and output overflow found during teardown. It records cleanup failure
separately so a later observation cannot clear it. It allows asset removal after
confirmed child exit and settlement of the boot handoff. Cleanup failures,
unresolved mutations and uncertain baseline restoration retain ownership.
The asynchronous release step prepares release.
The lifecycle alone returns `release-authorized` after timely preparation
and verified restoration. Durable release belongs to the host adapter tracked
in issue #16.

For a future cleared live run, capture the private baseline directory's device
and inode at reservation. Check the identities of recorded assets before
deleting them and verify that the same baseline directory is empty afterward.
Keep the baseline directory in place. If ownership, child exit or restoration
is uncertain, preserve the reservation and the owned assets that need
inspection. Record the failed stage privately and stop the run. Resume only
after the fixture-slot owner verifies what remains and clears the reservation.
Never sweep by process name or remove unrelated files.
[Persistent baseline decision](https://github.com/agiledevel/bronzepilot/issues/16#issuecomment-8092139270)

The locked tests use synthetic observations, owned-resource models and
controlled clocks. Run them offline with
`pnpm exec vitest run scripts/lib/linux-guests.test.ts scripts/lib/linux-guest-release.test.ts`.
Each real guest still requires a separately approved readiness run and
interrupted recovery on a fresh overlay. Record live evidence without host
identifiers, credentials or probe marker values.

## Offline package preparation

The offline package disc is separate from the NoCloud seed. Prepare it from
official distribution packages before the live run, record its complete package
closure and SHA-256, and confirm the digest before attaching it as an ISO with
label `BPTP05PKG`. Resolve the full dependency closure against the pinned base
and stage the original signed Ubuntu archive metadata or Fedora RPM signatures.
Use the distro trust roots already in the guest. Keep the NoCloud seed within
8 MiB and limit the package disc to 4 GiB. An incomplete offline closure fails.

For a cleared guest installation, mount the disc read-only at
`/run/bronzepilot-tp05/media` with a parent directory traversable by the package
manager's unprivileged user. Configure APT to read only the local `ubuntu`
archive with its signed Jammy, updates and security metadata. Configure DNF5
to read only the local `fedora` repository with RPM signature checks enabled.
Keep the guest offline through the package transaction.

After independent review, place each approved ISO and its receipt at
`~/.cache/bronzepilot-scratch/16/offline/<guest-id>/packages.iso` and `packages.json`.
The private directory uses mode 0700. The receipt contains `imageSha256` from
the pinned base record, the ISO length in `bytes`, and its `sha256`. Record the
reviewed package list, upstream signatures and ISO digest on the issue before
accepting the receipt. Require these inputs before KVM preflight. Verify the
private ISO copy against the receipt and confirm its volume ID and read-only
state before attaching it.

The package receipts cannot be produced until these inputs are established.

- Ubuntu needs the exact package closure against the pinned Jammy base with
  valid signed release and package indexes for `jammy`, `jammy-updates` and
  `jammy-security`. Include any by-hash index paths used on the media and keep
  APT signature and expiry checks enabled.
- Fedora needs the exact x86_64 and noarch RPM closure against Fedora 45,
  valid local repository metadata and packages verified by the Fedora 45 key.
- Both discs need an actual dependency-resolution check against the matching
  image, a runtime-only package inventory, and a measured ISO length within
  the limit. The graphical login, Mutter display round trip, encrypted keyring
  initialization, and store/compare/delete probe still need native evidence.

### Build recipe for a separately approved staging run

Recipe documentation is approved. Executing it requires clearance naming the
isolated builder, its existing tools, the package origins and the staging
limits. The fixture allowlist covers approved read-only media consumption.
Host package installs, changes to shared caches, existing containers and guest
Internet access remain outside this method.

| Pinned base                                 | Exact package repository roots for staging                                                                                                                                                                   | Resolver inputs                                                                                                             |
| ------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | --------------------------------------------------------------------------------------------------------------------------- |
| Ubuntu 22.04 amd64, build `20261213`        | [Ubuntu Archive](https://archive.ubuntu.com/ubuntu/) for `jammy` and `jammy-updates`, [Ubuntu Security](https://security.ubuntu.com/ubuntu/) for `jammy-security`                                            | `main` and `universe` for `amd64` and applicable `all` packages, the verified base's dpkg status and Ubuntu Archive keyring |
| Fedora Cloud Base 45 x86_64, build `45-1.4` | [Fedora 45 Everything](https://dl.fedoraproject.org/pub/fedora/linux/releases/45/Everything/x86_64/os/) and [Fedora 45 Updates](https://dl.fedoraproject.org/pub/fedora/linux/updates/45/Everything/x86_64/) | `x86_64` and `noarch`, the verified base's RPM database and Fedora 45 package key                                           |

1. Use one fresh `0700` staging root under
   `~/.cache/bronzepilot-scratch/16/media-stage/<guest-id>/<run-id>/` at a time.
   Keep approved metadata, the base package database and resolver state, the
   selected package payloads, and the disc build in separate subdirectories of
   that root. Keep the pinned base read-only. Verify its length, SHA-256 and
   standalone format before extracting its package state into the isolated
   resolver. Keep the extracted base databases and keyrings read-only as
   reference inputs. Give the solvers their own working copies. Save the base
   digest, package manager versions, enabled sources, architecture and key
   fingerprints. Never resolve against the builder's host package database.
2. Limit the staging fetcher to direct HTTPS requests to the repository roots
   above, with no redirects or automatic retries. Bound aggregate metadata and
   package transfer to 4 GiB and 30 minutes per guest, and staging use to 12 GiB
   excluding the pinned base. Stop at any bound and retain the acquisition
   record. Base acquisition has its own existing 8 GiB and 20-minute bounds
   and requires its separate fixture clearance. Limit the completed ISO to
   4 GiB and keep the NoCloud seed within 8 MiB.
3. Freeze and authenticate metadata before selecting payloads. Save the exact
   URL, retrieval time, SHA-256 and available signature for every repository
   metadata file. Use the same metadata generation for resolution, fetching and
   replay. Run both resolution passes with network unavailable and write only to
   the isolated staging root. Use the package selections below. Record the
   resulting package names, versions, architectures,
   source paths, lengths, digests and dependency reasons. Reject foreign
   architectures, unapproved removals or downgrades, and development tools.

**Ubuntu archive.** Fetch each pocket's original `InRelease` or `Release` and
detached signature. Verify it using the Ubuntu Archive keyring from the pinned
base, then verify every selected `Packages` index under the signed release hash
chain. Preserve the `dists/` layout and the required by-hash paths. Point APT
only at the staged `file:` archive and the copied dpkg status. Use
`apt-get --simulate --no-install-recommends install` with
`gdm3 gnome-session gnome-shell gnome-keyring libsecret-tools dbus-x11 xwayland`.
Use the same selection and omit recommends during replay and guest installation.
Save the transaction. Map each selected version to its
authenticated `Filename`, `Size` and `SHA256`. Fetch that payload from its
approved origin and preserve its `pool/` path under the ISO's `ubuntu/` tree.
Reject digest conflicts for the same path. Replay the transaction with the
complete local archive and verify that every selected `.deb` is present and
matches its index. Compare the replay inventory with the original transaction.
Check metadata expiry through the intended install window. Refresh expired
metadata and rebuild the receipt with the newly resolved set.
[Ubuntu archive integrity](https://documentation.ubuntu.com/security/software-integrity/archive-verification/)

**Fedora repository.** Freeze release and updates metadata under their original
repository roots. Validate the upstream metadata according to the pinned
DNF5 trust policy and verify its indexes against `repomd.xml`. Point DNF5 at
staged `file:` repositories and a disposable install root with the copied RPM
database. Resolve
`gdm gnome-session gnome-shell gnome-keyring libsecret dbus-x11 xorg-x11-server-Xwayland`
with release `45`, `--setopt=install_weak_deps=False` and `--assumeno`.
Use the same selection with weak dependencies off during replay and guest
installation. Retain the fully resolved transaction
before it declines installation and treat any resolution error as failure.
Fetch each selected RPM from the recorded metadata path and verify its digest
and package signature against the Fedora 45 key from the pinned base. Preserve
those original RPMs. Construct `fedora/repodata/` for the verified closure with
an existing `createrepo_c`, then replay resolution with only the final `fedora/`
repository and the guest's signature policy. Compare the replay inventory with
the original transaction. If that policy requires signed
metadata and the local repository lacks a signature the guest already trusts,
stop for a separate signer or repository decision. Keep signature checks enabled.
[Fedora signing keys](https://fedoraproject.org/security/)
[DNF5 signature policies](https://dnf5.readthedocs.io/en/stable/dnf5.conf.5.html)

**Seal and verify.** Place only the completed `ubuntu/` or `fedora/` repository
in the ISO tree. Reject unsafe paths or symlinks that escape the tree, and make
the repository traversable by the guest package manager's unprivileged user.
Use the approved builder's `genisoimage`, then generate the three-field receipt
from the finished ISO and the pinned base digest. This example assumes
`stage`, `media_tree` and `base_sha` are already set and verified, and the stage
has no previous ISO or receipt.

```bash
set -euo pipefail
umask 077
iso="$stage/packages.iso"
receipt="$stage/packages.json"
test ! -e "$iso" && test ! -e "$receipt" || exit 1
[[ "$base_sha" =~ ^[0-9a-f]{64}$ ]] || exit 1
genisoimage -quiet -volid BPTP05PKG -rock -joliet -output "$iso" "$media_tree"
bytes=$(stat -c %s -- "$iso")
(( bytes >= 32840 && bytes <= 4 * 1024 * 1024 * 1024 )) || exit 1
sha=$(sha256sum < "$iso")
sha=${sha%% *}
jq -n --arg imageSha256 "$base_sha" --argjson bytes "$bytes" --arg sha256 "$sha" \
  '{imageSha256: $imageSha256, bytes: $bytes, sha256: $sha256}' > "$receipt"
chmod 0400 -- "$iso" "$receipt"
```

Inspect the finished ISO read-only with the builder's existing ISO tooling.
Confirm its `BPTP05PKG` volume ID, repository layout, inventory and digests, and
compare its contents against the verified payload and metadata lists. Record
the base and metadata digests, transaction, builder tool versions, measured
downloads, peak scratch use, ISO size and digest, and signature verification
results. Review that evidence before placing the ISO and receipt in the private
offline input directory. A rebuild gets a newly measured and reviewed receipt.

The builder and its existing read-only image tooling, version-matched package
managers, key verification tools, `createrepo_c`, `genisoimage`, ISO inspection
tool and bounded fetcher remain to be confirmed. Neither signed package closure
has been resolved or assembled. Transfer, scratch and ISO sizes are unmeasured.
This procedure and an offline solver result do not establish graphical login,
vault readiness or interruption recovery.
