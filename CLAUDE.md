# Lattice (Local-First) — Agent & Developer Guide

## Overview

**Lattice (local-first)** is a macOS-first Tauri 2 desktop app (Rust core + Svelte 5 frontend) and
the desktop control center in the three-component local-first ecosystem alongside
[`abhi-gill/herdr-fleet-local`](https://github.com/abhi-gill/herdr-fleet-local) and
[`abhi-gill/brain-vault-local`](https://github.com/abhi-gill/brain-vault-local) (default loopback
brain `http://127.0.0.1:8080/mcp`) for managing:

- **Local Herdr herds** under `$HOME/herd-*` (zero SSH, zero VPS dependencies).
- **Read-only Herd Inbox** snapshots from `~/.local/share/herd/inbox`.
- **Multiple MCP brains** — both local (loopback HTTP or stdio) and remote HTTPS — with strict
  per-brain isolation, SSRF protection, and OS-keychain-only credentials.
- **Per-herd brain switching** across local and remote brains directly from the Fleets board.

## Architecture & Security Boundaries

- **Privileged I/O lives in Rust (`src-tauri/`).** The webview communicates only through the
  allowlisted commands in `src-tauri/commands.list` (mirrored in `src-tauri/src/lib.rs`,
  `src-tauri/capabilities/main.json`, `dist-isolation/index.js`, and pinned by SHA-256 in
  `tests/audit/agent-readonly.test.ts`).
- **Secrets never enter the webview or config files.** Credentials live in the OS keychain via the
  `secrets` crate; there is no secret-getter command.
- **No shell execution (`sh -c`).** Local herd provisioning and actions (`git`, `gh`, `bash
  provision-local.sh`, `bin/herd`, `bin/herd-team`) run via `Command::new` with validated argv
  slices and strict input validation.
- **Fleet-config repo is user-configured** via `local_herd_config_set` (`repo_url` and `repo_dir`
  under `$HOME`). No org or repository URL is hardcoded.
- **Brain URLs** are validated by `brain_client::netpolicy::validate_endpoint` (HTTPS or loopback
  HTTP; metadata/link-local addresses blocked; redirects never followed).

## Key Directories

- `src-tauri/src/commands/fleet.rs` — local herd bridge, refresher thread, IPC commands
- `src-tauri/src/commands/fleet/local.rs` — `$HOME/herd-*` discovery, `herdr` reads, brain probes
- `src-tauri/src/commands/fleet/provision.rs` — fleet repo config/sync, provisioning, lifecycle, brain switching
- `src-tauri/src/commands/fleet/inbox.rs` — strictly read-only inbox reader
- `src-tauri/crates/brain-client/` — isolated N-brain MCP client
- `src/views/shell/AppShell.svelte` — `Fleets | Inbox | Brains` shell
- `src/views/fleet/FleetBoard.svelte` — local herd cards, lifecycle actions, brain switcher
- `src/views/fleet/LocalHerdCreate.svelte` — configurable fleet repo + herd creation form
- `src/views/inbox/InboxView.svelte` — read-only Herd Inbox viewer
- `src/views/brains/` — multi-brain control center

## Verification Commands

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
pnpm vitest run src/views/ src/ipc/ tests/audit/ tests/ci/ tests/csp.test.ts
cargo test --manifest-path src-tauri/Cargo.toml --lib commands::fleet
cargo test --manifest-path src-tauri/Cargo.toml --test acl_drift --test no_secret_getter --test brain_surface --test sync_surface --test brain_config
```

## Platform Notes

- Rust toolchain is pinned in `rust-toolchain.toml` (1.90.0).
- Node 22+ and `pnpm` 10 are required.
- Keep code cross-platform where practical; macOS is the primary target.
