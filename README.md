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

- a git repo URL (`git@github.com:<owner>/<repo>.git` or `https://github.com/<owner>/<repo>.git`), and
- a local checkout path inside your home directory (default `~/Github/herd-fleet`).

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
