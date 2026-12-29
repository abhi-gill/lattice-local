# Sync, Auth & End-to-End Crypto (Phase 3)

Lattice syncs a Markdown vault across machines behind pluggable auth, with first-class conflict
handling and an opt-in end-to-end encryption model. Everything privileged — the network client,
crypto, and secrets — lives in the Rust core; the WebView never touches net/crypto/keychain directly
(the `sync_*` / `auth_*` Tauri commands are the only surface, and none returns secret material).

This document states the model **and its honest limitations** (D-11 git plaintext paths, D-12 v1
metadata leak, E2E on the custom backend only). Decisions are cited by their Phase-3 `D-xx` id
(`.planning/phases/03-sync-auth-crypto/03-LOCKED-DECISIONS.md`).

---

## 1. Providers (D-15, SYNC-01/05)

Sync is provider-agnostic behind the `SyncProvider` trait. A provider is selected from a
**secret-free** `SyncProviderConfig { kind, endpoint, make_default }`; the credential (if any) is
injected from the keychain at the Tauri layer, never baked into config. Nothing is
hardcoded-endpoint-only.

- **Custom backend (default).** The in-repo `sync-server` (axum) — an opaque-id blob store with
  argon2id accounts. It is the only provider that supports E2E path privacy. Deploying it is
  **owner-gated** (like macOS signing in Phase 0, D-15); tests run it in-process on `127.0.0.1:0`.
- **Git (alternative, SYNC-05, D-11).** Any git remote via `git2`. Good for owner-controlled hosts
  and offline/local remotes. **Git records plaintext file paths and content** — see §6.

The sync HTTP client is always built through `brain_client::netpolicy::build_http_client`, which
pins `redirect::Policy::none()` and the SSRF/DNS-pin guard (D-01). No provider hand-rolls its own
`reqwest` client (enforced by `audit-sync-boundary.mjs` rule **S4**).

## 2. Convergence & conflicts (SYNC-01/02, D-14)

Each device keeps a **per-device version vector (VV)** per file. Sync reconciles against `notify` +
the `vault-fs` `WriteLog` so applying a remote change does not re-trigger the watcher (no
self-trigger loops). Two clients editing disjoint files converge to identical on-disk state.

When two devices edit the **same** file concurrently (VVs are `Concurrent`, neither dominates), the
incoming version is written **losslessly** as a conflict copy —
`Note (conflict <device> <ISO8601>).md` — via `vault-fs::atomic_write` (temp + rename). The base
note is **never silently overwritten**; both versions survive and sync as distinct files (SYNC-02,
the lossless invariant). This is proven deterministically by
`sync-core/tests/conflict.rs::conflict_never_overwrites`, and the `neg_sync_last_writer_wins`
negative control proves a last-writer-wins mutation FAILS that test.

## 3. End-to-end encryption (SYNC-03/04, D-05/06/07/08)

E2E is opt-in and applies to the **custom backend only**.

- **Envelope (D-05).** `age` (X25519 + ChaCha20-Poly1305, audited — never hand-rolled). One random
  **Vault Data Key (VDK)** encrypts note content.
- **Key hierarchy.** The VDK is wrapped once per enrolled **device public key** and once to a
  **recovery public key**. Device private keys live in the OS keychain only.
- **Path privacy (D-06).** The server stores content AND path as ciphertext: a random opaque
  `file_id` (the server indexes by it and never sees a plaintext path) plus a per-file encrypted
  metadata record. The client keeps a local plaintext manifest rebuilt by decrypting. A rename is a
  cheap meta-only re-encrypt; all path/lookup logic stays client-side.
- **No silent plaintext fallback (D-07).** A new device with no device key and no recovery kit
  **refuses** to sync E2E data — it never degrades to plaintext. Proven by
  `sync-crypto/tests/e2e.rs::no_plaintext_fallback`; the `neg_crypto_plaintext_fallback` control
  proves a mutation that disables the guard FAILS. The server-side ciphertext-only guarantee is
  proven by `sync-core/tests/e2e_integration.rs::server_sees_only_ciphertext` +
  `scripts/audit-e2e-ciphertext.mjs` (a canary scan of the real raw-store dump); the
  `neg_server_sees_plaintext` control proves a plaintext-push mutation FAILS.
- **Recovery kit (SYNC-04, D-08).** A **passphrase-wrapped age identity**, shown ONCE at enable
  time. Reinstall recovery = enter the passphrase → unwrap the recovery key → re-derive the VDK →
  decrypt the store. A wrong passphrase fails cleanly
  (`sync-crypto/tests/e2e.rs::recovery_kit_roundtrip`).

## 4. Auth (AUTH-01/02/03, D-09/10)

- **Built-in account (AUTH-01, D-09).** A backend username/password account, **argon2id-hashed
  server-side** — the non-OAuth sign-in. The client receives an opaque session token (keychain-only).
- **OAuth/OIDC presets (AUTH-02, D-10).** Google / GitHub / Microsoft ship as **editable** presets
  (issuer / client_id / scopes fields) with an **empty `client_id`** — the owner fills in their own
  (BYO client, public PKCE, no client secret shipped).
- **Custom OIDC issuer (AUTH-03).** Any issuer via OIDC **discovery** + PKCE S256 over a loopback
  `127.0.0.1:0` redirect, reusing the hardened `brain-client` oauth path (`state` CSRF check + RFC
  9207 `iss` check). Verified against a mock issuer in `auth/tests/oidc.rs`.

## 5. Keychain-only tokens + Windows chunking (AUTH-04, D-13)

All tokens live **only** in the OS keychain — never in a file or a log line (the `redact` registry
scrubs them). The single production keychain reader is `auth/src/store.rs::TokenStore` (enforced by
`audit-sync-boundary.mjs` rule **S2**). The **Windows Credential Manager 2560-byte per-entry cap** is
handled by a **chunking layer in the shared `secrets` crate** (`secrets::chunked`): a large token is
split across numbered sibling keychain entries and reassembled byte-identical — still keychain-only,
never a wrapping-key file. Proven by `secrets/tests/chunk.rs`; the `neg_token_to_disk` control proves
a mutation that writes a token to disk FAILS `chunk.rs::token_never_touches_disk`.

## 6. Honest limitations (surfaced, not silent)

- **Git syncs PLAINTEXT paths and content (D-11).** E2E path-encryption (§3) is the **custom backend
  only**. The git provider inherently records plaintext file paths/content in the remote (standard
  git trust model); the opaque-blob-in-git alternative destroys git's diff/history value and is
  rejected. Stated in the Sync settings UI and here. Use git only with a remote you trust.
- **v1 metadata leak (D-12).** Even under E2E, the custom server learns file **count, sizes, and
  timing** for v1 (no padding/batching). Full metadata-hiding is deferred.
- **E2E is custom-backend-only.** Enabling E2E has no effect on a git provider.
- **CRDT / live collaboration is out of scope (D-16).** v1 sync is file-delta + version-vector
  conflicts; real-time co-editing (yrs/automerge) is a later milestone.

## 7. Running a local sync-server (owner-gated deploy, D-15)

The server is in-repo but **not** auto-deployed. For local testing:

```sh
cd src-tauri
# defaults: SYNC_SERVER_ADDR=127.0.0.1:8787, SYNC_SERVER_DATA_DIR=./sync-server-data
cargo run -p sync-server --bin sync-server
```

The automated suites do **not** need this — they spin the real router in-process on an ephemeral
port. Real hosting (TLS, a public address, backups) is an owner responsibility.

## 8. Running & reading the exit gate

One command runs the whole Phase-3 gate and exits non-zero on any failure:

```sh
bash scripts/verify-phase3.sh
```

Steps (counts-only output; note names / content / crypto canaries are never printed, T-03-18-1):

1. `cargo test --workspace`
2. load-bearing suites — convergence / conflict / e2e_integration (sync-core), e2e (sync-crypto),
   account (sync-server), oidc (auth), chunk (secrets)
3. lattice `sync_surface` + `acl_drift` + `no_secret_getter` + `sync_commands`
4. `cargo clippy --workspace --all-targets -- -D warnings`
5. `pnpm test` + `audit:sync` + `audit:e2e` (+ their self-tests)
6. `pnpm check` (svelte-check)
7. Playwright `e2e/sync-auth.spec.ts`
8. `bash scripts/run-negative-controls.sh` — the four Phase-3 controls each FAIL their mapped test
   (plus the Phase-4/5 regression controls)
9. dependency hygiene — exactly one `reqwest 0.13.x`, no duplicate / no 0.12 (D-02)
10. command surface — exactly 21 `sync_`/`auth_` commands, none secret-shaped (D-13)

The static sync/auth boundary audit (`node scripts/audit-sync-boundary.mjs`, rules S1–S7) runs inside
step 5; `--self-test` exercises every rule against a conforming + a violating fixture.

## 9. Owner-gated manual checks (non-blocking, environment-gated)

These need the owner's real environment and are **not** part of the automated gate (the gate is green
against an in-process localhost server, a mock OIDC issuer, and a cap-simulating keychain on macOS):

1. **GUI visual check (03-17 Task 3).** `pnpm tauri dev` → open Sync settings → confirm the D-11
   (git plaintext) and D-12 (metadata) notices render; sign in; confirm status reaches `converged`;
   confirm the E2E recovery kit is shown exactly once at enable.
2. **Real two-machine convergence.** Deploy `sync-server` to your own host, link two real machines,
   edit a note on both, confirm convergence and a conflict copy.
3. **Real OAuth sign-in.** Fill a preset's real `client_id` (Google/GitHub/Microsoft) or a real
   custom issuer and sign in once in the browser.
4. **Real Windows Credential Manager chunking.** Run the token store/reload on a real Windows host to
   exercise the chunking path under the actual 2560-byte cap (Phase-6 bring-up territory).

See `.planning/phases/03-sync-auth-crypto/03-VALIDATION.md` for the full per-requirement verification
map and the Manual-Only table.
