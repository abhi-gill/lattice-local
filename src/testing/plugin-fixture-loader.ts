// Test-only: turn a pinned real-plugin fixture into the CJS factory the loader activates (05-14).
//
// The shipping loader serves hash-pinned bytes as `window.__latticeDefine("<id>", function(module,
// exports, require, process, Buffer, global, setImmediate, __dirname, __filename){ <bytes> })` via a
// `<script src="lattice-plugin://…">` tag under `script-src 'self' lattice-plugin:` (D-02, proven by
// spike S1 and the Playwright spec). A vitest/jsdom unit cannot run an external-src script, so this
// helper Function-constructs the SAME 9-arg factory from the pinned bytes and registers it through
// `defineFactory` — the exact handle `activate()` consumes. Function construction is the test-only
// equivalent of the real script parse; it lives in src/testing (never production, never plugin-host
// shim code where eval is banned). CSP fidelity is proven by the real-engine Playwright test, not here.
import { createHash } from "node:crypto";
import { existsSync, readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { defineFactory, type PluginFactory } from "../plugin-host/loader/define";

// vitest runs with cwd at the repo root; resolve fixture dirs against it (avoids node:url/dirname,
// which the TEST-ONLY node shims intentionally do not declare).
const REAL_DIR = resolve("fixtures", "plugins", "real");
const SYNTHETIC_DIR = resolve("fixtures", "plugins", "synthetic");

/** Read a committed SYNTHETIC fixture's main.js bytes (always present; our own code, not pinned). */
export function readSyntheticFixture(id: string): string {
  return readFileSync(join(SYNTHETIC_DIR, id, "main.js"), "utf8");
}

export interface RealFixture {
  present: boolean;
  dir: string;
  mainBytes?: string;
  manifest?: Record<string, unknown>;
  styles?: string;
  sha256?: string;
}

/** Load a fetched real-plugin fixture by id (gitignored; absent in a clean CI until fetch runs). */
export function readRealFixture(id: string): RealFixture {
  const dir = join(REAL_DIR, id);
  const main = join(dir, "main.js");
  if (!existsSync(main)) return { present: false, dir };
  const mainBytes = readFileSync(main, "utf8");
  const sha256 = createHash("sha256").update(readFileSync(main)).digest("hex");
  const manifestPath = join(dir, "manifest.json");
  const manifest = existsSync(manifestPath)
    ? (JSON.parse(readFileSync(manifestPath, "utf8")) as Record<string, unknown>)
    : undefined;
  const stylesPath = join(dir, "styles.css");
  const styles = existsSync(stylesPath) ? readFileSync(stylesPath, "utf8") : undefined;
  return { present: true, dir, mainBytes, manifest, styles, sha256 };
}

/**
 * Build the CJS wrapper factory from the pinned bytes and register it under `id` so `activate(id,…)`
 * can take it. Mirrors the 9-param signature the Rust scheme emits (define.ts PluginFactory).
 */
export function defineRealFactory(id: string, mainBytes: string): void {
  const factory = new Function(
    "module",
    "exports",
    "require",
    "process",
    "Buffer",
    "global",
    "setImmediate",
    "__dirname",
    "__filename",
    mainBytes,
  ) as unknown as PluginFactory;
  defineFactory(id, factory);
}
