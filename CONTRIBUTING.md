# Contributing to Lattice (Local-First)

Thank you for your interest in contributing! This repository is the public, local-first edition of Lattice.

## Scope & Public-Repo Hygiene

- **Local-first only:** keep this repository free of SSH bridges, VPS configuration, or remote-host automation.
- **No personal or org-specific data:** do not commit personal paths, usernames, emails, private org/repository URLs, tokens, or signing keys.
- **User-configured fleet repos:** fleet-config repository URLs and local paths are configured by the user at runtime, never hardcoded.

## Prerequisites

- macOS 12+ (primary target)
- Xcode Command Line Tools
- Rust `1.90.0` (pinned in [`rust-toolchain.toml`](rust-toolchain.toml))
- Node.js 22+
- `pnpm` 10

## How to Contribute

1. Fork [`abhi-gill/lattice-local`](https://github.com/abhi-gill/lattice-local) and clone your fork.
2. Create a topic branch from `main` (for example, `feat/your-feature` or `fix/your-bug`).
3. Make your changes using [Conventional Commits](https://www.conventionalcommits.org/) (`feat:`, `fix:`, `docs:`, `test:`, `chore:`, `refactor:`, `perf:`, `ci:`).
4. Run the verification suite below and ensure all checks pass.
5. Open a pull request against `main` describing what changed, why, and how you tested it.

## Security & Architecture Invariants

Every pull request must preserve these invariants:

- **5-way IPC command allowlist:** any added, removed, or renamed Tauri command must stay in sync across:
  1. `src-tauri/commands.list`
  2. `src-tauri/src/lib.rs`
  3. `src-tauri/capabilities/main.json`
  4. `dist-isolation/index.js`
  5. SHA-256 hash in `tests/audit/agent-readonly.test.ts`
- **No shell execution:** subprocesses in Rust must use `Command::new` with validated argv slices — never `sh -c`.
- **Keychain-only credentials:** secrets live exclusively in the OS keychain via the `secrets` crate and must never enter the webview, logs, or config files. Do not add secret-getter IPC commands.
- **Per-brain isolation & SSRF policy:** all brain URLs must pass `brain_client::netpolicy::validate_endpoint` (HTTPS or loopback HTTP; metadata/link-local addresses blocked; HTTP redirects never followed).
- **Read-only Herd Inbox:** the inbox viewer must remain strictly read-only.

## Verification Checks

Run these checks before opening a pull request:

```bash
pnpm lint
pnpm check
pnpm test:unit
pnpm run audit:boundary
pnpm run audit:brain
pnpm run audit:sync
pnpm run audit:plugin
node scripts/audit-updater-config.mjs
node scripts/check-versions.mjs
pnpm build
pnpm run audit:bundle
cargo test --manifest-path src-tauri/Cargo.toml --workspace
```

## Review, Merge & Release Policy

- All pull requests require passing CI checks (`frontend`, `rust-byte-stability`, `macos-bundle-smoke`, `update-loop`) and explicit review from the repository maintainer listed in [`.github/CODEOWNERS`](.github/CODEOWNERS).
- Merging to `main` and creating or updating `v*` release tags are restricted to the repository owner.
- Do not open pull requests that bump version numbers or alter release tags unless asked by the maintainer.

## License

By contributing to this repository, you agree that your contributions will be licensed under the MIT License ([`LICENSE.md`](LICENSE.md)).
