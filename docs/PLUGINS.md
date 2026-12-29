# Plugins (Obsidian plugin-compat layer)

Lattice runs a **small, curated set** of unmodified real Obsidian community plugins through an
`obsidian`-API compatibility shim. This document is the honest account of what that means: the trust
model, the loader, the permission model, the four per-plugin statuses, the kill-switch, and how to
run and read the exit gate. It is deliberately blunt about the limits — **"run any plugin is never
the release gate"** (owner standing directive, D-01).

The curated set and everything in this doc are pinned to **obsidian API 1.14.4** (D-13).

---

## The honest trust model (read this first — D-01)

A plugin's `main.js` runs **in-realm**: in the same WebView, against the real DOM, using the
**editor's own `@codemirror/*` / `@lezer/*` instances**. This is not a sandbox, and it is not an
accident — `registerEditorExtension`, `ItemView`, `MarkdownRenderer`, etc. only work if the plugin
and the editor share one CodeMirror. There is no iframe, no worker, no separate JS realm for plugin
code.

Consequences, stated plainly:

- **The Tauri capabilities ACL is NOT a per-plugin boundary.** Any in-realm JavaScript — including a
  plugin — can call every Tauri command listed in `capabilities/main.json` (Tauri
  GHSA-57fm-592m-34r7). The ACL gates *the WebView as a whole*, not *a plugin within it*.
- **The grant toggles are not a defense against hostile code.** They stop *well-behaved and buggy*
  plugins from doing things they were not permitted to, and they drive the consent UX. A plugin that
  is actively malicious and curated-but-compromised can ignore them by calling lower-level surfaces
  directly. Grants limit **what a plugin is expected to do, not what hostile code could do.**
- **`exec.git` can run arbitrary code.** Git executes repo-local `.git/config` / hooks, which can run
  programs. We screen argv, `-c`, and the environment (below), but a hostile *repository* remains a
  code-execution vector. This is disclosed in the grant-consent dialog and here (D-08).

### So what *is* the real security control?

Three things, none of which is the grant table:

1. **The curated, sha256-pinned supply chain (the primary control, D-12).** Only four specific
   plugins at four specific versions with four specific `main.js` hashes can load at all. A different
   release — even a newer official one — is *"unverified — not loaded"* until a new curated manifest
   ships inside a Lattice app update. There is **no third-party install, no marketplace, and no
   auto-update of plugin code.** Trust reduces to "do you trust these four exact audited files",
   enforced by a byte hash.
2. **The CSP (a browser-enforced network gate).** `script-src 'self' lattice-plugin:` means a plugin
   cannot pull or `eval()` remote code; `form-action 'none'` and the navigation policy close the
   form-submit / top-level-navigation exfiltration channel (A3). No `'unsafe-eval'` anywhere.
3. **The Rust token brokers.** Every brokered effect (fs / data / exec / http) is authorized in Rust
   against a random per-activation token, with **deny > allow** and unknown-resource = deny. The
   WebView can never mint a token or self-elevate a grant; elevation is natively confirmed (D-05/D-06).

This residual risk — in-realm plugins with app-level reach — is **accepted and disclosed**, because
the curated+pinned set plus the CSP plus the brokers is a far stronger practical posture than "run
any plugin," and the owner explicitly chose a curated tested top-N rather than an open plugin market.
PLGN-06's "a plugin cannot exceed its granted scope" is therefore **scoped to brokered effects +
well-behaved plugins**; the adversarial case is documented, not claimed solved.

### The dual gate (every brokered effect passes two checks)

```
plugin main.js (in-realm)
  → obsidian shim (JS grant table: expected-behavior gate, consent UX)       ← gate 1 (soft)
    → src/ipc/plugins → Tauri command plugin_fs/plugin_data/plugin_exec/plugin_http
      → Rust broker: token valid? grant allows resource? deny>allow? path/host/argv screened?  ← gate 2 (hard)
        → hardened crate (vault-fs / netpolicy / stdio_command)
```

Gate 1 is honest-but-soft (it can be bypassed by code that skips the shim). **Gate 2 is the one that
actually holds**, and it never trusts a JS-supplied plugin id — only the Rust-minted token (D-05).

---

## The loader and the CSP (D-02, Spike S1)

`eval`, `new Function`, and `blob:` scripts are forbidden by the shipping CSP and we do **not** add
`'unsafe-eval'`. Instead a plugin is loaded through a **Rust custom URI scheme**:

- `lattice-plugin://localhost/<id>/main.js` on macOS/Linux; `http://lattice-plugin.localhost/` on
  Windows.
- The Rust handler **re-hashes the bytes against the pinned sha256** and only then serves, wrapped as
  `window.__latticeDefine("<id>", function(module, exports, require, process, Buffer, global,
  setImmediate, __dirname, __filename){ <bytes> })`, and **only for curated ids**. Tampered or
  unpinned bytes are refused in Rust *before* anything is served.
- The scheme is **not** a Tauri command (D-03); the boundary audit (`audit-plugin-gate.mjs`, rule P4)
  asserts it is registered in Rust and absent from `commands.list`.

**The exact shipping CSP delta** (`src-tauri/tauri.conf.json`, asserted by `tests/csp.test.ts` and
`audit-plugin-gate.mjs` P3):

```
default-src  'self'
script-src   'self' lattice-plugin:        ← the ONLY widening (the hash-pinned loader scheme)
style-src    'self' 'unsafe-inline'
img-src      'self' data: asset:
font-src     'self'
connect-src  ipc: http://ipc.localhost     ← unchanged: no new network origin
object-src   'none'
form-action  'none'                        ← A3: closes form-submit / top-level-nav exfiltration
```

There is no `worker-src blob:` — a plugin's Blob-URL worker (e.g. data-files-editor's linter) stays
blocked by design; editing still works, the lint feature degrades loudly.

**Spike S1** proved this in a *real system WKWebView* (not Playwright, whose WebKit differs): a
hash-pinned `lattice-plugin://` script executes under the shipping CSP with no eval relaxation, and
tampered bytes are refused in Rust. It is re-provable any time with `scripts/plugin-selftest.sh`
(app selftest), and mirrored in the Playwright harness for the UI specs.

---

## The grant model and the broker surface

A fresh install gets only the **manifest-declared minimum** grant set. Widening a grant requires a
**native confirmation dialog** in Rust (D-06); the WebView always calls `plugin_grants_set` with
`confirmed = false` and so can never self-elevate. Grants persist in app-data (Rust-only), never in
the vault and never in a plugin's `data.json`.

The register-once broker surface is exactly **ten `plugin_*` commands** (D-04; ops multiplexed via
enums, no secret-shaped command names):

| Command | Role |
|---|---|
| `plugin_list` | enumerate the curated set + install/active state + compat |
| `plugin_install` | stage a curated, hash-verified plugin |
| `plugin_activate` | mint a random per-activation token; load under the loader |
| `plugin_deactivate` | revoke the token, kill children, tear down |
| `plugin_grants_get` / `plugin_grants_set` | read / natively-confirm grants (deny > allow) |
| `plugin_fs` | brokered vault FS — reuses `vault-fs` (`VaultPath`, `check_allowed_resolved`, `atomic_write`, `WriteLog`); denies `..`/absolute/symlink/`.git`/`.env`/`.obsidian`-write/other plugins' dirs; carve-out only for the plugin's own dir (D-07) |
| `plugin_data` | read/write `<vault>/.obsidian/plugins/<id>/data.json` only on explicit `saveData()`, atomic, size-capped, never at load; secret-shaped keys routed to Rust/keychain, never logged (D-09) |
| `plugin_exec` | `git` only — reuses the Phase-4 `stdio_command` pattern (`env_clear`, fixed PATH, native confirmation, kill-on-drop, children tracked per token); argv/`-c`/env denylist (D-08) |
| `plugin_http` | reuses `brain-client::netpolicy` (SSRF classes + DNS pinning) plus a per-plugin host allow-list (D-07) |

Grant resources map onto these brokers (fs.vault, data, exec.git, net, …); the Settings panel lists
each with an honest label and consent copy.

**Reach it in the app:** command palette → **"Community plugins: manage"** (Settings > Community
plugins). The panel shows the curated set, their pinned sha256 and compat badge, install / activate /
deactivate, and per-plugin grant toggles. A widening opens the honest consent dialog before Rust is
asked; a refused widening never appears enabled (the UI reflects Rust-persisted state only).

---

## Per-plugin status (the four curated plugins)

Honest statuses against the pinned hashes at API 1.14.4 (full detail in
`.planning/phases/05-plugin-compat-layer-last/compat-expectations.json`):

| Plugin | Version | Status | Summary |
|---|---|---|---|
| data-files-editor | 1.4.0 | **works** | walking skeleton: loads, registers its TextFileView for json/yaml/xml/txt, edits round-trip via `vault.modify` (sha/WriteLog) |
| project-manager (dotpm) | 2.5.2 | **works** | 6 ItemViews, Modal/Menu, `processFrontMatter` byte-stable; bundled Temporal fallback in the Temporal-absent system WKWebView |
| obsidian-git | 2.41.1 | **partial** | status/stage/commit/pull/push via the system `git` CLI; several views and the credential flow are not supported |
| obsidian-icon-folder (Iconize) | 2.14.7 | **partial** | settings tab, in-note icon primitives, editor-title icons, suggester, icon-pack download; the explorer DOM facade is deferred |

### works — with honest sub-caveats

- **data-files-editor (works).** Its linter runs in a Blob-URL worker that the CSP blocks
  (`worker-src blob:` is intentionally absent, D-02) — **lint degrades, editing still works**.
- **project-manager (works).** The system WKWebView has **no `Temporal`**; the plugin activates via a
  bundled fallback, proven in a *real* WKWebView by `scripts/plugin-selftest.sh` (Playwright's WebKit
  *does* have `Temporal` and is not trusted for this). Its **local HTTP API is loud-unsupported**:
  `window.require` is `undefined` by design, so enabling that setting throws a clean `Error` (it ships
  off, `localApiEnabled: false`).

### partial — the specific reasons

- **obsidian-git (partial).**
  - **askpass credential flow is UNSUPPORTED by design (D-08):** `GIT_ASKPASS` / `SSH_ASKPASS` /
    `GIT_SSH_COMMAND` are dropped and `GIT_TERMINAL_PROMPT=0` is forced. Auth relies on the user's
    **credential helper / ssh-agent** (owner config `disablePush: true`). This is the main reason the
    status is partial.
  - diff / hunk / line-author views use bundled Hogan templates that call `new Function`, blocked by
    the CSP (no `'unsafe-eval'`).
  - `window.electron.shell.showItemInFolder` is unsupported (Lattice is Tauri, not Electron; the
    "show in system explorer" menu item is never added).
  - sync `fs.statSync` / `existsSync` are served only from the activation preflight snapshot; every
    other sync fs call throws `UnsupportedApiError` loudly (never a silent wrong shape).
- **obsidian-icon-folder / Iconize (partial).**
  - **The private file-explorer DOM facade is DEFERRED (D-10).** `leaf.view.fileItems[path]` and
    `leaf.tabHeaderInnerIconEl` are undocumented and **fail loudly** (`UnsupportedApiError`), never a
    half-facade. Lattice's native explorer already draws folder icons, so enabling the plugin's
    injection would double-draw; and this is the one place the shim would grow open-endedly. Because
    Lattice exposes no `file-explorer` leaf, the plugin's explorer path finds no leaf and no-ops.
  - **Post-processors / editor-suggests are not yet AUTO-invoked.** The plugin registers its
    `registerMarkdownPostProcessor` / `registerEditorSuggest` without error and the icon primitives
    render, but Lattice's reading view / editor do not yet drive those registered sinks automatically
    (a later host-sink integration plan owns this). `registerEditorExtension` **is** wired (editor-title
    icons add a real CM6 extension). **This is not the D-10 explorer facade** — it is tracked
    separately in `deferred-items.md`.

---

## Pin re-audit policy (D-12)

- Each curated artifact is pinned to an **exact sha256** of its `main.js`. The loader re-hashes on
  every serve and **fails closed** on mismatch.
- A different plugin release (different sha) is **"unverified — not loaded."** There is **no
  auto-update of plugin code**; a new version only becomes loadable when a new curated manifest ships
  inside a Lattice app update.
- The owner's **installed copies** (`~/Obsidian/.../.obsidian/plugins/`) and the **GitHub release
  asset** can legitimately diverge in hash (e.g. a local reinstall, a different build). Only bytes
  matching the pinned sha256 load; anything else is reported unverified. Re-audit = fetch the pinned
  asset, confirm the sha256, and if a new version is wanted, cut a new curated manifest + app update.

---

## Kill-switch, safe mode, and the watchdog (PLGN-07, D-07)

- **Soft unload** tears down the plugin's commands, views, editor extensions, styles, and timers.
- **Rust teardown** revokes the activation token, kills any child processes (git), and persists the
  plugin as `disabled`.
- An **activation watchdog** writes a marker before a plugin activates; if activation crashes/hangs
  and the app restarts, the marker triggers a **safe-mode start** (plugins off) so a bad plugin can
  never wedge the app. A busy-loop plugin is proven disable-and-reloadable.

---

## Fixtures, and how to run / read the gate

**Fixtures are never committed.** The four real `main.js` files are confidential third-party code;
only their pinned sha256 lives in the repo. Fetch them into a gitignored dir:

```bash
node scripts/fetch-plugin-fixtures.mjs                       # pinned GitHub release assets (sha256-verified)
node scripts/fetch-plugin-fixtures.mjs --from-vault <COPY>   # copy from a COPY of the vault's .obsidian/plugins
node scripts/fetch-plugin-fixtures.mjs --self-check          # offline proof the hash gate fails closed
```

Every fetch re-hashes in memory and fails closed on mismatch — bytes are never written on a bad hash,
and never printed.

**The exit gate** is one command:

```bash
bash scripts/verify-phase5.sh
```

It runs, sequentially and fail-fast: the Rust workspace tests + the `plugin_surface` / `acl_drift` /
custom-scheme subset, clippy, `pnpm test:unit` + `lint` + `check`, the capabilities boundary audit,
`audit-plugin-gate.mjs` (P1–P7), `scan-plugin-api.mjs --check` (every obsidian export a curated plugin
uses is implemented or explicitly unsupported — **loud-fail, never silent**), `csp.test.ts`,
`test:plugins:bytes` (**B1**: a plugin loading/activating writes **no note file**), the plugin
Playwright specs (real / adversarial / grants / kill), the **negative controls**
(`run-negative-controls.sh`: each deliberately-broken build is proven to FAIL its mapped test), and
assertions that the shipping CSP is exactly the delta above and that the broken-build features never
leak into a default feature set. Output is counts-only; it never prints plugin bytes, secrets, or
vault content. Exit 0 = Phase 5 is closed.

The negative controls are what make the suite trustworthy, and — per D-01 — **the features that prove
the suite must never be the features that ship** (`audit-plugin-gate.mjs` P7 enforces this).
Remember: a green gate proves the curated+pinned loader, the brokered boundary, the kill-switch, and
the honest statuses. **It does not, and is not meant to, prove that an arbitrary plugin runs.**

---

## Owner manual checks (GUI-only, non-blocking)

CI uses fetched fixtures / a vault COPY and never touches the owner's confidential live vault. Two
checks can only be done by the owner, from a GUI session, and do **not** block the gate:

1. **Real-WKWebView PM Temporal-absent fallback.** From a GUI terminal, after fetching the fixtures
   (`node scripts/fetch-plugin-fixtures.mjs --from-vault <COPY-of-vault>`), build with `--features
   e2e` and run `bash scripts/plugin-selftest.sh`. It activates project-manager via the bundled
   fallback in the **Temporal-absent** system WKWebView. (Absent fixture ⇒ clean skip.)
2. **Real obsidian-git push with real credentials.** Launch the built app (`pnpm tauri dev`),
   activate obsidian-git, and run one push against a real remote using your **credential helper /
   ssh-agent**. **askpass is unsupported by design (D-08)** — if a push needs an interactive askpass
   prompt it will not work; configure a credential helper or ssh-agent instead.

Optionally also: in Settings > Community plugins, activate each curated plugin once and confirm the
compat badge matches (works / works / partial / partial); toggle a plugin's fs grant off and confirm
its writes fail cleanly; disable a plugin and confirm the kill-switch works.
