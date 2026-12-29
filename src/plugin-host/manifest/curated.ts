// TS-side curated plugin manifest (Phase 5, D-12 strict hash pin + D-01 curated supply chain).
//
// This MIRRORS the Rust curated set (src-tauri; scripts/fetch-plugin-fixtures.mjs CURATED) so the
// frontend can reason about the pinned id/version/sha256, the per-plugin DECLARED grant minimum
// (D-06 — a fresh install gets only this; elevation is native-confirmed), and the committed compat
// TARGET status (05-LOCKED-DECISIONS curated table). It is NOT a second source of truth for loading:
// the Rust scheme handler re-hashes bytes against the pin before serving (D-02/D-12). This table
// drives the byte-stability harness (05-14 Task 2), the compat report, and consent UX copy.
//
// Keeping the sha256 strings here lets tests cross-check the fetched fixture against the same pin
// the Rust side enforces, without the frontend ever importing privileged code.

/** A declared grant resource (opaque string the Rust grant table evaluates, deny>allow — D-05). */
export type DeclaredGrant = "vault.fs" | "own-dir.fs" | "net" | "exec.git";

/** Honest per-plugin compatibility target (05-VALIDATION §7; recorded in compat-expectations.json). */
export type CompatStatus = "works" | "partial" | "unsupported";

export interface CuratedPlugin {
  /** Curated id = the plugin's manifest id = the `.obsidian/plugins/<id>` dir name. */
  id: string;
  /** Pinned release version (Obsidian tag convention, no `v` prefix). */
  version: string;
  /** Full sha256 of the pinned `main.js` (D-12). Fixtures are re-hashed against this. */
  sha256: string;
  /** The manifest-declared minimum grant set a fresh install receives (D-06). */
  declaredGrants: DeclaredGrant[];
  /** Committed compatibility TARGET for the pinned artifact against API 1.14.4. */
  compat: CompatStatus;
  /** Short note on the measured status (kept honest — D-01, never "works" when it does not). */
  note: string;
  /**
   * The measured supported surface (mirrors compat-expectations.json `supported[]`). Present for the
   * `partial` plugins so the honest report shows exactly what works. report.test.ts cross-checks this
   * against the committed compat-expectations.json and FAILS if the two diverge (Pitfall 3).
   */
  supported?: readonly string[];
  /**
   * The measured partial reasons (mirrors compat-expectations.json `reasons[]`). Present for the
   * `partial` plugins — the honest "why not fully `works`" list, incl. git's askpass/CSP/diff limits
   * and icon-folder's deferred explorer facade (D-10) + the not-yet-auto-invoked post-processor caveat.
   */
  reasons?: readonly string[];
}

/** Host-reported Obsidian API version (D-13): curated set max minAppVersion is 1.13.0; report 1.14.4. */
export const CURATED_API_VERSION = "1.14.4";

/**
 * The four curated, hash-pinned plugins. Order follows strict value order (05-RESEARCH primary
 * recommendation): data-files-editor (walking skeleton) first.
 */
export const CURATED: readonly CuratedPlugin[] = Object.freeze([
  {
    id: "data-files-editor",
    version: "1.4.0",
    sha256: "e30cf8dfb7a667ecbddce6e91e9da1d088b2f1b92b79920b74d25e7153acaca4",
    declaredGrants: ["vault.fs"],
    compat: "works",
    note: "walking skeleton — registerView/registerExtensions TextFileView for json/yaml/xml/txt; lint runs in a Blob-URL worker blocked by CSP (degrades; editing still works, D-02 — worker-src blob: NOT added).",
  },
  {
    id: "project-manager",
    version: "2.5.2",
    sha256: "01923b1167cb6ddef60700b6f481a4dcdac16bb9884681b14d2fffcf096e69e0",
    declaredGrants: ["vault.fs"],
    compat: "works",
    note: "largest pure-obsidian consumer; its local HTTP API is loud-unsupported (off by default, degrades gracefully).",
  },
  {
    id: "obsidian-git",
    version: "2.41.1",
    sha256: "5cf57c38e2ababa0dea270c73961f93eacba74799588d35f1053014f91f4ed9d",
    declaredGrants: ["vault.fs", "exec.git"],
    compat: "partial",
    note: "status/stage/commit/pull/push via system git (D-08); askpass credential flow unsupported.",
    supported: [
      "status, stage/unstage, commit, pull, push via the system git CLI (plugin_exec broker, D-08)",
      "SimpleGit manager selected because Platform.isDesktopApp=true (useSimpleGit = Platform.isDesktopApp, D-13)",
      "FileSystemAdapter.getBasePath() resolves; branch status bar + history list render; CM6 extensions + 5 views register",
      "Node builtins polyfilled: fs(statSync/existsSync from the preflight snapshot), fs/promises, path, os, util, events over the brokers; child_process.spawn('git') streamed over plugin_exec; process scrubbed; Buffer lazy (buffer@6.0.3)",
    ],
    reasons: [
      "askpass credential flow UNSUPPORTED by design (D-08): env scrubbed (GIT_ASKPASS/SSH_ASKPASS/GIT_SSH_COMMAND dropped), GIT_TERMINAL_PROMPT=0; auth relies on the user's credential helper / ssh-agent (owner config disablePush:true)",
      "diff/hunk/line-author views rely on bundled Hogan templates that call `new Function`, blocked by the shipping CSP (script-src 'self', no 'unsafe-eval', D-02)",
      "window.electron.shell.showItemInFolder unsupported (the vault adapter is not a FileSystemAdapter instance, so the 'show in system explorer' menu item is never added; Lattice is Tauri, not Electron)",
      "sync fs.statSync/existsSync (from @kwsites/file-exists) are served ONLY from the activation preflight snapshot (vault base dir, .git, git path); every other sync fs call throws UnsupportedApiError (Pitfall 6)",
      "fs/promises.stat/appendFile/copyFile have no plugin_fs broker backing and throw loudly (never a silent wrong shape)",
      "a concurrently running Obsidian with the same auto-backup config would double-commit (owner config: auto-backup after file change)",
    ],
  },
  {
    id: "obsidian-icon-folder",
    version: "2.14.7",
    sha256: "b68bcfd318d678892f671736e54396fd72414180736e58f164fb17a3f72a22e1",
    declaredGrants: ["own-dir.fs", "net"],
    compat: "partial",
    note: "settings tab / in-note icons / editor-title icons / suggest work; file-explorer DOM facade deferred (D-10).",
    supported: [
      "the unmodified 2.14.7 bundle loads and onload() completes; migrates + saves settings to data.json via plugin_data on load (NEVER a note file — bytes-stable green, D-09)",
      "settings tab renders via display(); registers a settings tab, markdown post-processors (in-note icons), an EditorSuggest, and editor extensions (editor-title icons, reading editorInfoField/editorLivePreviewField from 05-12)",
      "getIcon/getIconIds render bundled SVGs (SVG DOM, no HTML sink in shim code, L-09); requireApiVersion('1.7.2')=true + loadIfDeferred() resolves immediately (1.7.2 deferred-views compat extension)",
      "app.internalPlugins.getPluginById('file-explorer'|'bookmarks') -> {enabled:true} (sanctioned compat extension, 05-11/05-17); every other core id -> {enabled:false}, never a silent undefined",
      "requestUrl (icon-pack download) routes through the plugin_http broker carrying the activation token (D-07: SSRF/DNS-pinned + per-plugin host allow-list + net grant, enforced in Rust); a disallowed host is DENIED loudly",
      "vault.adapter.list (icon-pack dir scan) wired over plugin_fs; vault.adapter.exists/mkdir brokered",
    ],
    reasons: [
      "the private file-explorer DOM facade is DEFERRED (D-10): leaf.view.fileItems[path] and leaf.tabHeaderInnerIconEl are undocumented and FAIL LOUDLY (UnsupportedApiError), never a silent half-facade. It is the one place the shim would grow open-endedly, and Lattice's native explorer already draws folder icons -> enabling it would double-draw",
      "because Lattice exposes no Obsidian `file-explorer` view leaf, icon-folder's explorer-injection path finds no leaf and no-ops (no double-draw) — consistent with 'run any plugin is never the release gate'",
      "in-note icons and the EditorSuggest are proven at the shim-mechanism level (the plugin registers them and the icon primitives render); Lattice's reading view / editor do not yet AUTO-invoke registered markdown post-processors / editor suggests (those PluginHost sinks are unwired in the convergence host, owned by a later integration plan) — this is NOT the D-10 explorer facade",
    ],
  },
]);

/** Look up a curated plugin by id (undefined if not in the curated set — "unverified, not loaded"). */
export function curatedById(id: string): CuratedPlugin | undefined {
  return CURATED.find((p) => p.id === id);
}

/** The curated ids, in value order. */
export function curatedIds(): string[] {
  return CURATED.map((p) => p.id);
}
