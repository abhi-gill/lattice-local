// Plugin-host bootstrap (05-14 convergence). The one module a host loads BEFORE any plugin
// activates. It does two things the sub-plans explicitly left for convergence:
//
//   1. Imports every self-registering obsidian-shim module for side effect, so the obsidian module
//      registry (05-10) is fully populated when a plugin does `require("obsidian")`. A plugin that
//      loads before, say, ui/setting.ts was imported would get a loud-fail stub for `Setting` even
//      though it is implemented — so the import order is load-bearing (05-13 patterns-established).
//   2. Imports the plugin-host stylesheets (own-authored ui.css over the obsidian-vars.css alias
//      tokens — never Obsidian's CSS, D-01/T-05-11-3) so hosted views and setting tabs are styled.
//
// It then exposes `buildActivation`, the reusable assembly that binds `app.workspace` to the live
// WorkspaceFacade, wires the PluginHost to the Workspace + CM compartment, and runs `activate`.
// The vitest real-plugin tests and the dev harness both go through this one path.

// --- (1) self-registering shim modules (order: value classes first, then UI, then utilities) ---
import { createApp, type CreateAppConfig } from "./obsidian-shim/app";
import "./obsidian-shim/view"; // View/ItemView/FileView/EditableFileView/TextFileView
import "./obsidian-shim/workspace-facade"; // registers Workspace
import "./obsidian-shim/ui/notice";
import "./obsidian-shim/ui/modal";
import "./obsidian-shim/ui/menu";
import "./obsidian-shim/ui/setting";
import "./obsidian-shim/ui/components";
import "./obsidian-shim/ui/suggest";
import "./obsidian-shim/ui/scope";
import "./obsidian-shim/ui/icons";
import "./obsidian-shim/markdown-renderer";
import "./obsidian-shim/misc";
import { installGlobals } from "./obsidian-shim/globals";

// Install the Obsidian prototype/global DOM helpers (el.createDiv/empty/…, Array/window globals)
// BEFORE any plugin runs — unmodified plugins call these ~hundreds of times (05-11). Idempotent.
installGlobals();

// --- (2) stylesheets (own-authored; obsidian-vars first so ui.css alias tokens resolve) ---
import "./styles/obsidian-vars.css";
import "./obsidian-shim/ui/ui.css";

import type { PluginManifest } from "obsidian";
import type { Workspace } from "../app/Workspace";
import { createNodePolyfills, electronShim, type GrantCheck } from "./require-shim/builtins";
import { buildNodePolyfills, type NodePolyfillContext } from "./node-polyfills/index";
import { bufferSync, loadBuffer, makeProcess } from "./node-polyfills/process-buffer";
import { loadMoment } from "./obsidian-shim/misc";
import { requireFor, type PluginRuntime } from "./require-shim/resolver";
import { obsidianModule } from "./obsidian-shim/index";
import { WorkspaceFacade } from "./obsidian-shim/workspace-facade";
import { activate, type ActivationResult } from "./loader/activate";
import { buildPluginHost, type BuiltHost } from "./loader/host";
import { bootBlockReason, type BootBlock, type SafeModeDeps } from "./loader/safe-mode";
import { clearActivating, markActivating } from "./loader/watchdog";

/** Idempotent "ensure the shim registry is populated" seam (the import side effects above did it). */
export function importShimRegistry(): void {
  // No-op by design: the static imports above run at module evaluation. Callers import this module
  // for its side effects; this function exists so a caller can state the dependency explicitly.
}

export interface BuildActivationConfig {
  /** Curated plugin id; its factory must already be defined (served + `__latticeDefine`'d). */
  id: string;
  manifest: PluginManifest;
  /** The live model Workspace; the convergence binds a WorkspaceFacade over it to `app.workspace`. */
  ws: Workspace;
  /** Backing for the App facade (the model Vault/MetadataCache). */
  vault: CreateAppConfig["vault"];
  metadataCache: CreateAppConfig["metadataCache"];
  /** Rust-minted per-activation token + absolute vault base path (D-05). */
  token: string;
  basePath: string;
  vaultName?: string;
  /** Grant check for Node builtins (deny by default); DFE needs none, obsidian-git does (05-16). */
  grantCheck?: GrantCheck;
  /**
   * The live Node-builtin polyfill context (05-16). When provided, `require('fs'|'child_process'|…)`
   * returns the brokered polyfills and the plugin wrapper gets the scrubbed `process` + lazy `Buffer`
   * params. obsidian-git passes this; plugins that need no Node builtins (DFE/PM) omit it and keep the
   * loud-stub seam. The token/basePath must match the activation's.
   */
  nodePolyfills?: NodePolyfillContext;
  /**
   * Opt-in kill-switch gate (PLGN-07, 05-19). When set, `buildActivation` consults the boot gate
   * BEFORE loading the plugin (skipping it when global safe mode is on, it is disabled, or a stale
   * activation marker shows it crashed/hung on load last launch) and wraps the load in the activation
   * watchdog (persist `activating:<id>` before onload, clear after it completes). Omitted by the
   * real-plugin vitest harness and the dev harness, so their behavior is unchanged; the boot wiring
   * passes it to enforce the gate.
   */
  safeMode?: SafeModeDeps;
}

export interface BuiltActivation extends BuiltHost {
  result: ActivationResult;
  app: ReturnType<typeof createApp>;
  /** The WorkspaceFacade bound to `app.workspace` (used to host views / open files). */
  workspace: WorkspaceFacade;
}

/**
 * Assemble and run one activation: build the WorkspaceFacade + App facade with `app.workspace`
 * bound, wire the PluginHost to the Workspace + CM compartment, and invoke `activate(id, …)`.
 * Returns the activation result plus the setting-tab / command collectors the shell surfaces. Never
 * throws past here: a plugin throw during load is contained by `activate` and reported on
 * `result.status`.
 */
export async function buildActivation(cfg: BuildActivationConfig): Promise<BuiltActivation> {
  // The facade and the App are mutually referential (app.workspace === facade): build the facade,
  // create the App with it bound, then bind the App back onto the facade (05-14 convergence).
  const facade = new WorkspaceFacade(cfg.ws);

  const app = createApp({
    vault: cfg.vault,
    metadataCache: cfg.metadataCache,
    token: cfg.token,
    basePath: cfg.basePath,
    vaultName: cfg.vaultName,
    workspace: facade,
  });
  facade.bindApp(app);

  const built = buildPluginHost({ token: cfg.token, pluginId: cfg.id, workspace: facade });

  // When a node-polyfill context is supplied (obsidian-git), `require('fs'|'child_process'|…)` returns
  // the brokered polyfills; otherwise the loud-stub seam stays (DFE/PM need no Node builtins).
  const runtime: PluginRuntime = {
    obsidian: (pluginId) => obsidianModule(pluginId),
    nodePolyfill: cfg.nodePolyfills ? buildNodePolyfills(cfg.nodePolyfills) : createNodePolyfills(cfg.grantCheck),
    electronShim,
  };

  // The `buffer` package is lazy (D-14) and the wrapper param is handed synchronously to the factory,
  // so preload it here and inject the scrubbed `process` + loaded `Buffer` only when a node context is
  // active. Without a context the loader's default minimal shims remain (unchanged for DFE/PM).
  let globals: { process: unknown; buffer: unknown } | undefined;
  if (cfg.nodePolyfills) {
    // Preload the lazy `buffer` + `moment` modules so their wrapper param / obsidian.moment are ready
    // synchronously when onload runs (obsidian-git formats commit messages with moment, T-05-13-2).
    await Promise.all([loadBuffer(), loadMoment()]);
    globals = {
      process: makeProcess({
        platform: cfg.nodePolyfills.platform ?? "darwin",
        cwd: cfg.nodePolyfills.basePath,
        env: cfg.nodePolyfills.env,
      }),
      buffer: bufferSync(),
    };
  }

  const result = await activate(cfg.id, cfg.manifest, {
    app,
    require: requireFor(cfg.id, runtime),
    host: built.host,
    globals,
  });

  return { ...built, result, app, workspace: facade };
}

/** The outcome of a gated activation: either the plugin was held back, or it loaded (BuiltActivation). */
export type GatedActivation =
  | { gated: true; reason: NonNullable<BootBlock> }
  | ({ gated: false } & BuiltActivation);

/**
 * Kill-switch-aware activation (PLGN-07, 05-19). The one boot path that honors the gate:
 *   1. consult the boot gate (global safe mode > disabled > stale activation marker) and HOLD the
 *      plugin back when blocked — returning the reason so the shell can tell the user;
 *   2. otherwise persist the `activating:<id>` watchdog marker BEFORE load, run `buildActivation`,
 *      then clear the marker once load completes. A hang/crash during load never returns here, so the
 *      marker survives to the next launch and the gate starts the plugin in safe mode (crash recovery).
 * `buildActivation` itself is left untouched, so the real-plugin and dev harnesses (which do not pass
 * `safeMode`) are unaffected.
 */
export async function activateWithSafeMode(
  cfg: BuildActivationConfig & { safeMode: SafeModeDeps },
): Promise<GatedActivation> {
  const reason = await bootBlockReason(cfg.id, cfg.safeMode);
  if (reason !== null) return { gated: true, reason };
  await markActivating(cfg.id, cfg.safeMode);
  const built = await buildActivation(cfg);
  // Load completed (clean load or a contained onload failure both return here); clear the marker. A
  // true hang/crash would never reach this line, leaving the marker for next-launch safe mode.
  await clearActivating(cfg.id, cfg.safeMode);
  return { gated: false, ...built };
}
