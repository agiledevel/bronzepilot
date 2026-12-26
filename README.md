<div align="center">
  <img src="assets/app-icon.png" alt="Bronzepilot icon: a bronze Greek helmet with pilot goggles" width="128" height="128" />
  <h1>Bronzepilot</h1>
  <p>A desktop app for running Talos Linux clusters and their Kubernetes workloads.</p>
</div>

[Talos Linux](https://www.talos.dev) has no shell and no SSH: everything goes through its API. Bronzepilot puts that API and Kubernetes into one window, so you can follow a problem from a failing Pod down to the machine it runs on, and act on it there.

> **Early development.** There is no release yet. The features below describe the first version and are not all built.

## What it will do

- **Create clusters:** turn machines in Talos maintenance mode into a working cluster, step by step.
- **See what is wrong:** node health, services, disks, network and live logs, next to Pods, events and resources.
- **Manage Kubernetes:** browse and edit workloads, networking, storage, access rules and custom resources; open terminals, forward ports and manage Helm releases.
- **Work with Argo CD and Flux:** see what they manage and why something is not deployed, then sync, pause or resume it.
- **Change machines safely:** edit configuration with a preview, reuse patches, and upgrade Talos and Kubernetes node by node.
- **Recover:** back up etcd and restore a cluster with guidance.

## How it works for you

- **Local.** It runs on your computer and connects directly to your clusters over your network or VPN. There is no account, no hosted service and no telemetry by default.
- **Careful with credentials.** Cluster keys are stored encrypted, and only your operating system's vault can unlock them.
- **Clear about targets.** The cluster you are working on is always visible, and risky actions show what they will affect before they run.
- **Self-contained.** You do not need to install `talosctl`, `kubectl` or Helm.

## Platforms

Linux and Windows on x86-64, and macOS 13.3 or later on Apple Silicon and Intel. The first version supports Talos 1.14 and Kubernetes 1.35 to 1.37.

## Learn more

- [Product design](docs/design.md): the full feature list and the reasons behind it
- [Roadmap](docs/implementation-plan.md): what is being built, and in which order
- [Progress towards version 1](https://github.com/agiledevel/bronzepilot/milestone/1): what is done and what is next
- [Contributing](CONTRIBUTING.md): build it from source and work on it

## Licence

Copyright (C) 2026 the Bronzepilot authors.

Bronzepilot is free software under the [GNU General Public License, version 3](LICENSE) only (`GPL-3.0-only`). You may use, study, share and change it, at work too. If you distribute it, changed or not, pass on the source code and the same rights. It comes without any warranty.

Third-party components keep their own licences, listed in the [third-party notices](legal/THIRD-PARTY-NOTICES.txt).
