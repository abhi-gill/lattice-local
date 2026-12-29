# Updater

Lattice updates are driven entirely from Rust (`src-tauri/src/commands/update.rs`). The webview can call
`update_check` / `update_apply` only; it never supplies a version or URL, and no `updater:*` permission or
`@tauri-apps/plugin-updater` package exists. `update_apply` re-checks inside the command and installs only
what its own fresh check returned. The user path is `src/UpdateBanner.svelte` (shown by `App.svelte` when
`checkForUpdate()` finds an update).

## Downgrade defense (layers)

| # | Layer | Where |
|---|-------|-------|
| 1 | `tauri-plugin-updater` >= 2.12 (and CLI >= 2.12) so signatures carry the signed version | `Cargo.toml`, audit |
| 2 | `plugins.updater.requireSignedVersion: true` from the first release | `tauri.conf.json`, audit |
| 3 | Default newer-only version comparator; we never set a custom one | `lib.rs`, audit scans `src/` |
| 4 | `allowDowngrades` never set; no webview updater permission or JS plugin | config + capabilities, audit |
| 5 | Update-loop E2E scenario: inflated manifest + older signed artifact is rejected | plan 10 |

`node scripts/audit-updater-config.mjs` enforces layers 1-4. By default this local-first repository
ships with the updater **disabled** (`createUpdaterArtifacts: false` and no `plugins.updater` block
in `src-tauri/tauri.conf.json`). If you configure `plugins.updater` in a fork, the audit requires
HTTPS endpoints, a non-empty `pubkey`, `requireSignedVersion: true`, `createUpdaterArtifacts: true`,
and forbids `allowDowngrades` and `dangerous*` keys.

## Key custody

- The minisign private key never enters the repo (`*.key` is gitignored). Keep offline backups in two places.
- Losing the private key (or its password) permanently blocks updates for every installed copy: installed
  apps trust only the baked-in public key.
- The update feed (`latest.json`) is public and unsigned by design; trust comes from the minisign signature on the
  artifacts, verified against the baked-in pubkey (Pitfall 3).

## Dev key vs production key

Generate your own minisign keypair with `pnpm tauri signer generate` if you want to enable signed
updates in a fork. Never commit a private key (`*.key` is gitignored). If you keep a throwaway dev
pubkey in `scripts/dev-pubkey.txt`, `RELEASE_AUDIT=1 node scripts/audit-updater-config.mjs` refuses
to pass while `plugins.updater.pubkey` matches it.

When `createUpdaterArtifacts` is set to `true`, local builds need the signing key exported:

```sh
export TAURI_SIGNING_PRIVATE_KEY="$(cat ~/.tauri/lattice-dev.key)"
export TAURI_SIGNING_PRIVATE_KEY_PASSWORD=""
```

## E2E overlay (CI only)

`src-tauri/tauri.e2e.conf.json` is a merge overlay (http://127.0.0.1:8787 feed, `dangerousInsecureTransportProtocol`,
pubkey token `__E2E_PUBKEY__`). It is never used in release builds, and neither is `--features e2e`.

Verified mechanism (assumption A3): `pnpm tauri build --debug --bundles app --features e2e --config <temp overlay>`
does override `version`, `plugins.updater.pubkey` and `endpoints`; a temp overlay with `version: "0.0.9"` produced
`CFBundleShortVersionString` 0.0.9 with the 127.0.0.1:8787 endpoint compiled in. The build script (plan 10) writes
a temp copy with `__E2E_PUBKEY__` substituted and a lowered `version`.

Self-test drivers (feature `e2e` only): `--update-selftest` runs the same `run_apply` path as `update_apply`, writes
`{outcome, fromVersion, toVersion, error}` to `LATTICE_SELFTEST_OUT`, then exits (it does not `restart()`, which
would re-run the same argv and loop); the harness relaunches with `--report-version`, which writes `{version}` to
`LATTICE_VERSION_OUT` and exits.
