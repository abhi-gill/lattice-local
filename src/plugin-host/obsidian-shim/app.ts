// The `App` facade handed to every plugin constructor (D-01, PLGN-05 / PLGN-06).
//
// `App` wraps the stable Phase 1 `services()` objects (Vault/MetadataCache; Workspace is assigned
// by 05-12) in Obsidian's vocabulary. Three surfaces — `app`, `app.vault`, `app.metadataCache` —
// are wrapped in a LOUD-FAIL Proxy so that undocumented hot names plugins sometimes reach for
// (`internalPlugins`, `commands`, `plugins`, `setting`, `hotkeyManager`, `dom`, …) throw a
// descriptive `UnsupportedApiError` instead of silently returning `undefined` (D-01, T-05-11-1).
// Genuinely unknown names still return `undefined` so plugins may feature-detect.
//
// Exactly TWO undocumented members are implemented, as sanctioned compat extensions (05-RESEARCH
// Pattern 3): `internalPlugins.getPluginById(id) -> { enabled }` (icon-folder probes file-explorer
// / bookmarks) and `openWithDefaultApp(path)` routed through the existing `open_external` ipc seam.
// Every other undocumented access loud-fails.
import type { App } from "obsidian";
import { openExternal } from "../../ipc/external";
import { Events } from "../../model/events";
import type { MetadataCache } from "../../model/MetadataCache";
import { TFile } from "../../model/TFile";
import { TFolder } from "../../model/TFolder";
import type { Vault } from "../../model/Vault";
import { VaultAdapter } from "./adapter";
import { buildInternalPlugins, makeRequestUrl } from "./compat-extensions";
import { FileManager } from "./file-manager";
import { compatHitLog } from "./hit-log";
import { register } from "./index";
import { MetadataCacheFacade } from "./metadata-facade";
import { UnsupportedApiError } from "./unsupported";
import { VaultFacade } from "./vault-facade";

// Register the stable value classes so plugin `instanceof TFile/TFolder` checks and `extends Events`
// resolve to Lattice's own classes (tier-1 of the obsidian module registry, 05-10). Idempotent.
register("TFile", TFile);
register("TFolder", TFolder);
register("Events", Events);

/**
 * Undocumented `app.*` names that are known-hot but NOT supported. A read of any of these throws
 * (loud-fail) instead of returning `undefined`. The two sanctioned compat extensions
 * (`internalPlugins`, `openWithDefaultApp`) are implemented as real members below, so they never
 * reach this set.
 */
const HOT_UNSUPPORTED = new Set<string>([
  "commands",
  "plugins",
  "setting",
  "hotkeyManager",
  "dom",
  "foldManager",
  "viewRegistry",
  "embedRegistry",
  "mobileToolbar",
  "appId",
]);

/**
 * Wrap an instance surface so undocumented hot names loud-fail while implemented members pass
 * through. Known-hot-unsupported names throw `UnsupportedApiError`; genuinely unknown names return
 * `undefined` (feature-detection stays possible); JS protocol probes (`then`, Symbols) pass through.
 */
function loudSurface<T extends object>(target: T, label: string): T {
  return new Proxy(target, {
    get(t, prop, receiver) {
      if (typeof prop !== "string") return Reflect.get(t, prop, receiver);
      if (prop in t) return Reflect.get(t, prop, receiver);
      if (HOT_UNSUPPORTED.has(prop)) {
        throw new UnsupportedApiError(`${label}.${prop}`, `${label}.${prop} is not supported by Lattice (target API 1.14.4).`);
      }
      return undefined;
    },
    has(t, prop) {
      return Reflect.has(t, prop);
    },
  });
}

export interface CreateAppConfig {
  vault: Vault;
  metadataCache: MetadataCache;
  /** Rust-minted per-activation token + base path from `plugin_activate` (D-05). */
  token: string;
  basePath: string;
  /** Vault display name; defaults to the base-path folder name. */
  vaultName?: string;
  /**
   * The activating plugin's curated id. Used only to attribute sanctioned compat-extension hits
   * (internalPlugins.getPluginById / requestUrl) in the honest report. Optional: when the host does
   * not supply it (it is not threaded through the convergence bootstrap), compat hits are recorded
   * under a generic `plugin` attribution — the member is still recorded, only the id is coarse.
   */
  pluginId?: string;
  /**
   * The Obsidian `Workspace` facade (05-12). Bound here by the host bootstrap (05-14 convergence) so
   * plugins reach `app.workspace.{registerView,on,getLeaf,...}`. Left unset in unit tests that do not
   * exercise the workspace surface; reaching `app.workspace` then loud-fails like any missing member.
   */
  workspace?: object;
}

/** Namespace local-storage reads/writes to the vault so plugins never collide across vaults. */
function storageKey(vaultName: string, key: string): string {
  return `lattice:${vaultName}:${key}`;
}

/**
 * Build the loud-fail `App` facade for one activation. `workspace` is left unset here and assigned
 * by the workspace facade plan (05-12); until then reaching it loud-fails like any other missing
 * documented surface.
 */
export function createApp(cfg: CreateAppConfig): App {
  const adapter = new VaultAdapter({ token: cfg.token, basePath: cfg.basePath });
  const vaultFacade = new VaultFacade({ vault: cfg.vault, adapter, name: cfg.vaultName });
  const metadataFacade = new MetadataCacheFacade(cfg.metadataCache);
  const vaultName = vaultFacade.getName();
  const attributedId = cfg.pluginId ?? "plugin";

  // fileManager (05-15): trash/rename delegate to the vault facade; processFrontMatter is the
  // BYTE-STABLE per-key range splice over the 01-15 yaml CST — it NEVER re-serialises the block
  // (frontmatter.ts; threat T-05-15-1, CLAUDE.md data-safety invariant).
  const fileManager = new FileManager(vaultFacade);

  // Compat extension #1 (D-approved, 05-17): a tiny documented internalPlugins probe. file-explorer
  // and bookmarks (which Lattice provides natively) report enabled; every other core id reports
  // disabled — honest, never a silent undefined. Lives in compat-extensions.ts and is recorded in the
  // hit log as an `extension`. The private file-explorer DOM facade it would unlock stays DEFERRED
  // (D-10): the undocumented explorer-DOM members loud-fail (compat-extensions.unsupportedExplorerDom).
  const internalPlugins = buildInternalPlugins(attributedId, compatHitLog);

  // Compat extension #3 (05-17): an Obsidian-shaped `requestUrl` BOUND to this activation's token,
  // routed through the plugin_http broker (D-07 — SSRF/DNS-pinned + per-plugin host allow-list, net
  // grant-gated in Rust). icon-folder uses it to download an icon pack; the network effect never
  // leaves Rust. Registered into the obsidian module so `import { requestUrl } from "obsidian"`
  // resolves to the brokered function instead of the loud "unsupported" stub (index.ts tier 1).
  register("requestUrl", makeRequestUrl(cfg.token, attributedId, compatHitLog));

  const base: Record<string, unknown> = {
    vault: loudSurface(vaultFacade, "app.vault"),
    metadataCache: loudSurface(metadataFacade, "app.metadataCache"),
    fileManager,
    // Placeholders Obsidian always exposes; the real Keymap/Scope land with the UI plans.
    keymap: {},
    scope: {},
    // Compat extension #1: internalPlugins.getPluginById (recorded as a compat extension).
    internalPlugins,
    loadLocalStorage(key: string): string | null {
      return globalThis.localStorage?.getItem(storageKey(vaultName, key)) ?? null;
    },
    saveLocalStorage(key: string, data: unknown | null): void {
      const store = globalThis.localStorage;
      if (!store) return;
      const k = storageKey(vaultName, key);
      if (data === null || data === undefined) store.removeItem(k);
      else store.setItem(k, typeof data === "string" ? data : JSON.stringify(data));
    },
    // Compat extension #2: openWithDefaultApp(path) via the existing open_external ipc seam
    // (Rust enforces the scheme allow-list; this is the documented bridge, not a silent no-op).
    openWithDefaultApp(path: string): Promise<void> {
      return openExternal(path);
    },
  };

  // Bind app.workspace to the WorkspaceFacade when the host supplies it (05-14 convergence). When
  // absent (unit tests that don't touch the workspace), reaching app.workspace loud-fails as before.
  if (cfg.workspace) base.workspace = cfg.workspace;

  return loudSurface(base, "app") as unknown as App;
}
