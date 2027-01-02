# Brains (generic N-brain MCP client)

Lattice manages any number of MCP "brains". gbrain is one preset, not a special case. Everything
privileged (HTTP, stdio, OAuth, credentials) runs in the Rust core; the webview only sees
sanitized results.

## Concepts

- **Brain**: a configured MCP server `{id, name, endpoint, transport, scopes}`. Transports are
  streamable HTTP and stdio.
- **Preset**: a template that pre-fills a brain and its slot map. `gbrain` is the built-in preset.
- **Slot**: a capability role (search, recall, remember, getPage, pages, skills) mapped to one
  discovered MCP tool. A preset fills slots; otherwise the Connectors slot mapping shows
  "Not exposed" or lets you choose. The UI is driven by runtime discovery (`tools/list`,
  `resources/list`, `prompts/list`), not hardcoded tool names.
- **Active brain** is the single brain the panel targets (per vault). **Scope** is the set of
  brains a read may fan out across. Active and scope are per-vault UI state; Rust never reads them.
  Writes ignore scope entirely.

## Where things live

- Brain config: the Rust-only reserved KV key `_brains`. It is secret-free and not writable from the
  webview.
- Credentials: the OS keychain only. Static bearer credential under `brain:<id>`, OAuth bundle under
  `brain-oauth:<id>`. There is no getter command; the credential is read in Rust at request time
  and never returned to the webview. No command name contains the word "token"
  (`brain_set_credential`, `brain_clear_credential`).
- Per-brain cache and outbox: `<app-data>/brains/<id>/brain.db` (SQLite, 0600, with a brain-id check
  on open).

## Isolation guarantees

1. Each brain has its own client, transport, auth header and store. Nothing is shared.
2. HTTP redirects are never followed.
3. SSRF policy: a DNS-pinning resolver blocks loopback, private and CGNAT addresses unless that
   brain has the `allowPrivateNetwork` opt-in. Link-local and metadata addresses are always blocked.
4. Editing a brain's endpoint origin purges its credential(s) and holds its queued writes.
5. Writes take a single brain id; fan-out writes cannot be expressed. The `remember` slot comes only
   from a preset or an explicit user choice; MCP tool annotations are untrusted.
6. Scope gating: reads only reach brains in scope.
7. Removing a brain removes its credential, cache and queue.
8. Errors reach the UI as sanitized strings with a stable `[brain/<code>]` prefix, never containing
   credentials, queries, note text or paths. Brain content is rendered as text only.
9. stdio brains require a native confirmation dialog, run with a cleared environment (PATH plus the
   brain's own credential variable only), and their command is immutable (remove and re-add to
   change it).

## Offline behavior

Reads fall back to the per-brain cache, flagged stale. Writes go to a durable outbox with states:
`pending`, `sending`, `sent`, `failed`, `uncertain`, `held`, `blocked_auth`.

- `uncertain`: the request may or may not have reached the server (connection lost mid-send). It is
  never auto-resent unless the tool declares an idempotency key (`request_id`,
  `client_request_id`, `idempotency_key`). Check the brain, then retry or discard it manually.
- `held`: the brain's endpoint origin changed, so queued writes are paused. Review them, then retry
  or discard.
- `blocked_auth`: the brain needs credentials again. Sign in or re-enter the credential in
  Connectors, then retry.

## stdio and OAuth

- stdio: add a brain with the Local program transport. The app shows the command, one argument per
  line, and the credential variable name (never its value) and asks before saving.
- OAuth 2.1: for OAuth HTTP brains use Sign in; a loopback listener completes the flow and stores the
  bundle under `brain-oauth:<id>`. Cancel and timeout release the listener and leave no credential.
  Sign out clears it.

## gbrain preset

Add the gbrain preset in Connectors (default local endpoint `http://127.0.0.1:8080/mcp`, or change
it to any HTTPS endpoint such as `https://brain.example.com/mcp`) and paste your credential into
the Connectors field; it is stored in the keychain and not shown again. The app does not read
`GBRAIN_AUTHORIZATION` or `.mcp.json`; that environment variable is only for manual checks outside
the app.

To run a local `gbrain` HTTP MCP server paired with this preset, initialize a private vault from
[`brain-vault-local`](https://github.com/abhi-gill/brain-vault-local) and run
`./scripts/brain-serve.sh run` (or `./scripts/brain-serve.sh install-service` on macOS). It binds
strictly to `127.0.0.1:8080` and exposes `/mcp`, `/health`, and `/admin`.

### Optional: capture a secret-free capabilities fixture

1. Using your own credential outside the app, call `tools/list` on the gbrain server.
2. Remove anything secret (headers, tokens, account or host identifiers you do not want committed).
3. Replace the `provenance` field with a note on how and when it was captured.
4. Save as `fixtures/brain/gbrain-capabilities.json`.
5. Run `bash scripts/verify-phase4.sh`; its fixture step greps `fixtures/brain` for credential-looking
   strings.

This is optional and never blocks the gate.

## Running the gate

```
bash scripts/verify-phase4.sh
```

It runs, in order: workspace tests, the isolation suite, ACL drift / no-secret-getter / surface
tests, clippy, `pnpm test` (vitest, lint, boundary, brain audit), `pnpm check`, the R1-R12 static
audit, the Playwright brain specs and full regression, the negative controls, dependency hygiene
and the command-surface/fixture grep. Each step prints PASS or FAIL in a final table; the script
exits non-zero on any FAIL. Logs appear only for failing steps and summaries are counts-only.

The isolation suite is `src-tauri/tests/brain_isolation.rs`: cases `t_iso_01` through `t_iso_12`
cover token bytes on the wire (including reads), credential purge on origin edit, no redirects,
command output and logs, write routing under concurrent active-brain switching, no write fan-out,
cache and queue, scope enforcement, brain removal, stdio environment and UI confirm labels, plus
`t_iso_oauth` for two OAuth brains. Mock servers A, B and an attacker C record every request;
canary credentials are random per run.

`scripts/run-negative-controls.sh` builds the suite with seven deliberately broken variants (cargo
features `neg_*`, off by default) and requires the mapped isolation test to fail for each; PASS
there means the mutation was caught. Each variant build leaves large artifacts, so the script prunes
between builds; keep several GB free.
