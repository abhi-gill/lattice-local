# Lattice (Local-First)

A local-first macOS desktop control center (Tauri 2 · Rust · Svelte 5) for managing local **Herdr**
agent herds and **MCP brains** — with zero SSH or VPS setup required.

## What it does

- **Fleets (local herds):** automatically discovers every herd under `~/herd-*`, reads live agent
  states via `herdr`, opens individual agents or whole herds in Warp, and lets you create, start,
  stop, and launch teams from any fleet-config git repo you point it at.
- **Per-herd brain switching:** switch any local herd between local loopback HTTP brains
  (`http://127.0.0.1:<port>/mcp`, `http://localhost:<port>/mcp`) and remote HTTPS brains
  (`https://.../mcp`) right from the Fleets board.
- **Inbox (read-only, multi-inbox):** inspect shared, dedicated per-herd, and named herd inboxes (with per-role mailboxes, open questions, and delivery ticks) and switch a herd's active inbox directly from its fleet card.
- **Brains (multi-brain MCP client):** configure and inspect any number of local (stdio or loopback
  HTTP) and remote HTTPS MCP brains with strict per-brain isolation and OS-keychain credentials.
- **Zero VPS / zero SSH:** this repository contains no remote SSH bridge, VPS configuration, or
  personal keys.

## Cohesive Local-First Ecosystem

| Component | Repository | Role in the System |
| --- | --- | --- |
| **Desktop Control Center** | [`abhi-gill/lattice-local`](https://github.com/abhi-gill/lattice-local) (this repo) | macOS Tauri 2 app for managing local herds, switching per-herd brains & inboxes, read-only multi-inbox viewing, Vault editing, and isolated N-brain MCP access |
| **Fleet & Agent Teams** | [`abhi-gill/herdr-fleet-local`](https://github.com/abhi-gill/herdr-fleet-local) | Provisions local `~/herd-*` homes, Herdr sessions, dev & review rosters, CLI tools (`bin/herd*`), multi-inbox messaging, and usage governor |
| **Vault + MCP Brain** | [`abhi-gill/brain-vault-local`](https://github.com/abhi-gill/brain-vault-local) | Obsidian vault template and `gbrain` MCP server exposed via `scripts/brain-serve.sh` at `http://127.0.0.1:8080/mcp` |

## Architecture

Lattice is organized around a strict privilege boundary: the Svelte 5 webview communicates with the
Rust core exclusively through an allowlisted Tauri 2 IPC layer wrapped in Tauri's isolation pattern.
All filesystem, subprocess, network, and OS keychain access lives in Rust.

```mermaid
flowchart TB
  subgraph UI["Frontend (Svelte 5 + TypeScript Webview)"]
    Shell["AppShell (Fleets | Inbox | Brains)"]
    FleetUI["FleetBoard & LocalHerdCreate (lifecycle, brain & inbox switchers)"]
    InboxUI["InboxView (read-only multi-inbox viewer)"]
    BrainsUI["BrainsView & Control Center Dashboard (pages, graph, facts, links, timeline, tags, tokens, approvals, usage, health)"]
    VaultUI["Vault & App UI (CodeMirror 6 editor, explorer, search, backlinks, history, bookmarks, sync/auth, alerts, UpdateBanner, lattice-plugin:)"]
    Shell --> FleetUI
    Shell --> InboxUI
    Shell --> BrainsUI
    Shell --> VaultUI
  end

  subgraph SEC["Tauri 2 Security Boundary"]
    Boundary["Isolation Pattern (dist-isolation) | Strict CSP | lattice-nav-guard | 5-Way IPC Allowlist (commands.list + SHA-256 audit)"]
  end

  subgraph CORE["Rust Core (src-tauri + workspace crates)"]
    FleetSvc["Fleet & Provisioning (commands::fleet, local.rs, provision.rs, fleet-events — argv-only Command::new)"]
    InboxSvc["Read-Only Multi-Inbox Reader (commands::fleet::inbox)"]
    BrainSvc["Isolated N-Brain MCP Client (brain_state, brain-client, netpolicy SSRF & redirect guard)"]
    DashSvc["Control Center Session Service (cc-session)"]
    VaultSvc["Vault, Watcher, Index, Search & History (vault-fs, watcher, vault-index, vault-search, vault-history, bookmarks)"]
    SyncAuthSvc["E2E Encrypted Sync & Auth (sync-core, sync-crypto, auth)"]
    ObsSvc["Alerts, Telemetry, Dock & Redacted Logs (alerts, fleet-alerts, ntfy-channels, collector, event-log, dock_icon, logging, redact)"]
    PlatformSvc["Platform Services (secrets, plugin-host, kv, tauri-plugin-dialog, tauri-plugin-updater)"]
  end

  subgraph EXT["Local & External Integrations"]
    LocalHerds["Local Herds (~/herd-*), herdr CLI & User Fleet-Config Git Repo (git, gh, provision-local.sh, bin/herd, bin/herd-team)"]
    LocalInboxes["Herd Inboxes — Read-Only (~/.local/share/herd/inbox, ~/herd-*/state/inbox, ~/.local/share/herd/inboxes/*)"]
    MacOS["macOS Integrations (Warp Terminal, macOS Keychain, Dock / AppKit, OS Trash, Local Vault & App Data)"]
    MCPBrains["MCP Brains & Control Centers (local stdio, loopback http://127.0.0.1/mcp, remote HTTPS MCP & dashboard APIs)"]
    ExtServices["Optional External Services (ntfy alert push, OIDC / E2E sync server, fork-configured GitHub Releases updater feed)"]
  end

  FleetUI --> Boundary
  InboxUI --> Boundary
  BrainsUI --> Boundary
  VaultUI --> Boundary

  Boundary --> FleetSvc
  Boundary --> InboxSvc
  Boundary --> BrainSvc
  Boundary --> DashSvc
  Boundary --> VaultSvc
  Boundary --> SyncAuthSvc
  Boundary --> ObsSvc
  Boundary --> PlatformSvc

  FleetSvc --> ObsSvc
  BrainSvc --> PlatformSvc
  DashSvc --> PlatformSvc
  SyncAuthSvc --> PlatformSvc
  ObsSvc --> PlatformSvc

  FleetSvc --> LocalHerds
  FleetSvc --> MacOS
  InboxSvc --> LocalInboxes
  BrainSvc --> MCPBrains
  DashSvc --> MCPBrains
  VaultSvc --> MacOS
  ObsSvc --> MacOS
  ObsSvc --> ExtServices
  SyncAuthSvc --> ExtServices
  PlatformSvc --> MacOS
  PlatformSvc --> ExtServices
```

### Component & Integration Map

| Layer | Component | Responsibility & Crates / Modules |
| --- | --- | --- |
| **Frontend** | `AppShell` | Top-level `Fleets \| Inbox \| Brains` shell with persistent tab state and cross-view jumps (`src/views/shell/`). |
| **Frontend** | `FleetBoard` & `LocalHerdCreate` | Discovers local herds, displays live agent states, launches/stops teams, and switches per-herd brains & inboxes (`src/views/fleet/`). |
| **Frontend** | `InboxView` | Strictly read-only viewer for shared, dedicated, and named herd inboxes (`src/views/inbox/`). |
| **Frontend** | `BrainsView` & Dashboard | Multi-brain MCP management and control center views (pages, graph, facts, links, timeline, tags, tokens, approvals, usage, health) (`src/views/brains/`, `src/views/brain/`). |
| **Frontend** | Vault, Editor & Plugins | CodeMirror 6 markdown editor, explorer, search, backlinks, history, bookmarks, sync/auth panels, alerts, `UpdateBanner`, and curated `lattice-plugin:` host (`src/views/`, `src/editor/`, `src/plugin-host/`). |
| **Security Boundary** | Tauri 2 Isolation & Allowlist | `dist-isolation` wrapper, strict CSP, `lattice-nav-guard`, and 5-way-synced IPC allowlist (`src-tauri/commands.list`, `lib.rs`, `capabilities/main.json`, `dist-isolation/index.js`, `tests/audit/agent-readonly.test.ts`). |
| **Rust Core** | Fleet & Provisioning | `commands::fleet` (`local.rs`, `provision.rs`) and `fleet-events`; discovers `~/herd-*`, reads `herdr`, manages fleet-config repo & lifecycle via argv-only `Command::new` (no `sh -c`). |
| **Rust Core** | Multi-Inbox Reader | `commands::fleet::inbox`; strictly read-only reader across shared, dedicated per-herd, and named inboxes. |
| **Rust Core** | N-Brain MCP Client | `brain_state` and `brain-client`; isolated per-brain MCP connections with `netpolicy` SSRF validation and redirect blocking. |
| **Rust Core** | Control Center Session | `cc-session`; dashboard authentication and session service backed by OS keychain secrets. |
| **Rust Core** | Vault & Indexing | `vault-fs`, `watcher`, `vault-index`, `vault-search`, `vault-history`, and `bookmarks`. |
| **Rust Core** | Sync & Auth | `sync-core`, `sync-crypto`, and `auth` for optional E2E encrypted sync and OIDC authentication (`sync-server` lives in `src-tauri/crates/sync-server` as an optional dev/deploy target, not linked into the desktop binary). |
| **Rust Core** | Alerts, Telemetry & Logs | `alerts`, `fleet-alerts`, `ntfy-channels`, `collector`, `event-log`, `dock_icon`, `logging`, and `redact` (secret scrubbing). |
| **Rust Core** | Platform Services | `secrets` (OS keychain), `plugin-host` (hash-verified curated plugins), `kv` (app-data store), `tauri-plugin-dialog`, and Rust-driven `tauri-plugin-updater` (disabled by default). |
| **Local Integrations** | Local Herds & Tooling | `~/herd-*` directories, `herdr` CLI, and user-configured fleet-config git repo (`git`, `gh`, `provision-local.sh`, `bin/herd`, `bin/herd-team`). |
| **Local Integrations** | Herd Inboxes | Read-only access to `~/.local/share/herd/inbox`, `~/herd-*/state/inbox`, and `~/.local/share/herd/inboxes/*`. |
| **Local Integrations** | macOS Native | Warp Terminal launcher, macOS Keychain, Dock icon (`objc2-app-kit`), OS Trash, local vault folders, and app-data directory. |
| **External Integrations** | MCP Brains & Dashboards | Local `stdio` brains, loopback HTTP MCP (`http://127.0.0.1:<port>/mcp`), remote HTTPS MCP servers, and brain control center APIs. |
| **External Integrations** | Optional Services | `ntfy` alert push endpoints, optional OIDC / E2E sync server, and fork-configured GitHub Releases updater feed. |

## Quick start (macOS)

Requires macOS 12+, Xcode Command Line Tools, Rust (via `rustup`), Node 22+, and `pnpm` 10.

```bash
git clone https://github.com/abhi-gill/lattice-local.git
cd lattice-local
pnpm install --frozen-lockfile
pnpm mac:signing:setup   # optional: self-signed local cert so macOS Keychain "Always Allow" persists
pnpm mac:install
```

For an agent-assisted installation walkthrough, see [`ASK_AGENT_TO_INSTALL.md`](ASK_AGENT_TO_INSTALL.md).

## Configuring a fleet-config repo

Click **+ New local herd** on the Fleets tab and click **Configure** to supply:

- a git repo URL (for example `https://github.com/abhi-gill/herdr-fleet-local.git` or your fork), and
- a local checkout path inside your home directory (default `~/Github/herdr-fleet-local`; legacy
  `~/Github/herd-fleet` checkouts are still auto-discovered as a fallback).

Your repo is expected to provide `provision-local.sh`, `Teams/team.roles`, and optionally `bin/herd`
and `bin/herd-team`. If you only want to monitor existing `~/herd-*` directories, no fleet-config
repo is needed.

## Security model

- Credentials live only in the OS keychain (never in config files or webview state).
- Brain endpoints are validated against SSRF policies (HTTPS or loopback HTTP; metadata and link-local
  addresses are always blocked; HTTP redirects are never followed).
- Auto-updater artifacts are disabled by default (`createUpdaterArtifacts: false`); configure your own
  minisign key and HTTPS feed if you fork and distribute signed releases.

## Documentation

- [`ASK_AGENT_TO_INSTALL.md`](ASK_AGENT_TO_INSTALL.md) — step-by-step Mac install guide
- [`docs/BRAINS.md`](docs/BRAINS.md) — N-brain MCP client and isolation guarantees
- [`docs/UPDATER.md`](docs/UPDATER.md) — Rust-driven updater architecture
- [`docs/release.md`](docs/release.md) — release process for forks
- [`CONTRIBUTING.md`](CONTRIBUTING.md) — contributor guide, security invariants, and verification suite
- [`SECURITY.md`](SECURITY.md) — vulnerability reporting policy and security boundaries
- [`LICENSE.md`](LICENSE.md) — MIT license
- [`CLAUDE.md`](CLAUDE.md) — repository conventions and architecture notes

## License

MIT — see [`LICENSE.md`](LICENSE.md).

## Development checks

```bash
pnpm lint
pnpm check
pnpm run audit:boundary
pnpm run audit:brain
pnpm run audit:sync
pnpm run audit:plugin
node scripts/audit-updater-config.mjs
pnpm build
pnpm run audit:bundle
cargo test --manifest-path src-tauri/Cargo.toml --lib commands::fleet
```
