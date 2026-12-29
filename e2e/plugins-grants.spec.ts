import fs from "node:fs";
import { test, expect, type Page } from "@playwright/test";

// Grant-revocation under the REAL WebKit engine + the SHIPPING CSP (PLGN-06, D-05/D-06). The Rust
// deny>allow evaluator is cargo-tested authoritatively (tests/grants.rs, tests/fs.rs) and the
// negative control `neg_plugin_fs_escape` proves the broker catches a real break; this spec adds the
// vertical slice: a SYNTHETIC plugin, loaded through the no-eval loader, writes a note through its
// granted `vault.adapter` (-> `plugin_fs`, authenticated by the Rust-minted TOKEN, D-05). When the
// plugin's fs grant is REVOKED, the SAME write is denied by the broker with a clear error and the
// stored bytes DO NOT change — a revoked grant cannot be bypassed from in-realm JS (deny>allow).
//
// The broker here is a faithful in-page mock of `plugin_fs`: it trusts ONLY the minted token, applies
// the D-07 path deny-list, and decides deny>allow against a MUTABLE grant set — mirroring the Rust
// enforcement so the shim-side slice is meaningful. The authoritative enforcement is in Rust (05-07).

const SYNTHETIC_ID = "fs-writer";
const NOTE = "plugin-note.md";

// The synthetic plugin: benign, writes a legal vault note through its adapter and records any error.
const SYNTHETIC_SRC = `'use strict';
const { Plugin } = require('obsidian');
module.exports = class FsWriterPlugin extends Plugin {
  async onload() { this.lastError = null; }
  async writeNote(path, text) {
    this.lastError = null;
    try { await this.app.vault.adapter.write(path, text); return 'ok'; }
    catch (e) { this.lastError = String(e); return 'denied'; }
  }
};`;

// Shipping CSP, mirrored exactly + the dev harness's Vite HMR socket (01-16 precedent). Proves the
// synthetic plugin loads as a same-origin script under `script-src 'self'` (no eval, D-02).
const conf = JSON.parse(fs.readFileSync("src-tauri/tauri.conf.json", "utf8"));
const csp = Object.entries({ ...conf.app.security.csp, "connect-src": "'self' ws://localhost:1420" })
  .map(([k, v]) => `${k} ${v}`)
  .join("; ");

async function bootHarness(page: Page): Promise<void> {
  await page.route("**/harness.html", async (route) => {
    const res = await route.fetch();
    await route.fulfill({ response: res, headers: { ...res.headers(), "content-security-policy": csp } });
  });
  await page.route(`**/__plugin/${SYNTHETIC_ID}/main.js`, async (route) => {
    const wrapped =
      `window.__latticeDefine(${JSON.stringify(SYNTHETIC_ID)}, function(module, exports, require, process, ` +
      `Buffer, global, setImmediate, __dirname, __filename) {\n${SYNTHETIC_SRC}\n});\n`;
    await route.fulfill({ status: 200, contentType: "application/javascript", body: wrapped });
  });
  await page.addInitScript(() => {
    (window as unknown as { __violations: string[] }).__violations = [];
    document.addEventListener("securitypolicyviolation", (e) => {
      (window as unknown as { __violations: string[] }).__violations.push(`${e.violatedDirective} ${e.blockedURI}`);
    });
  });
  await page.goto("/harness.html");
}

test.describe("plugin grant revocation (real WebKit, shipping CSP, PLGN-06, D-05/D-06)", () => {
  test("a granted fs write lands; revoking the fs grant denies the SAME write with a clear error and NO file change", async ({ page }) => {
    const errors: string[] = [];
    page.on("pageerror", (e) => errors.push(e.message));
    await bootHarness(page);

    const out = await page.evaluate(
      async ([id, note, src]) => {
        void src;
        const [define, { activate }, shimIndex, { requireFor }, builtins, { VaultAdapter }, { registerMockCommand }] =
          await Promise.all([
            import("/src/plugin-host/loader/define.ts"),
            import("/src/plugin-host/loader/activate.ts"),
            import("/src/plugin-host/obsidian-shim/index.ts"),
            import("/src/plugin-host/require-shim/resolver.ts"),
            import("/src/plugin-host/require-shim/builtins.ts"),
            import("/src/plugin-host/obsidian-shim/adapter.ts"),
            import("/src/testing/mock-ipc.ts"),
          ]);

        // ── a faithful in-page plugin_fs broker: token-only identity + deny>allow against a MUTABLE grant ──
        const TOKEN = "tok-grants-e2e";
        const BASE = "/mock/vault";
        const store = new Map<string, string>();
        // The plugin's effective fs.vault grant (mutable: the test revokes it mid-run).
        const grant = { allowVault: true };
        // D-07 path deny-list (mirrors isDeniedWrite / vault-fs deny rules).
        const deniedPath = (p: string): boolean => {
          const n = p.replace(/^\/+/, "").replace(/\/+$/, "");
          return p.startsWith("/") || n.split("/").includes("..") || n === ".git" || n.startsWith(".git/") || n === ".env" || n.startsWith(".env/");
        };
        const permitsWrite = (): boolean => grant.allowVault; // deny>allow collapses to the single rule here
        registerMockCommand("plugin_fs", (args) => {
          if (args.token !== TOKEN) throw `[plugin/denied] unknown token`;
          const op = args.op as { op: string; path: string; contents?: string };
          switch (op.op) {
            case "exists":
              return { exists: store.has(op.path) };
            case "read":
              if (!permitsWrite()) throw `[plugin/denied] ${op.path}`;
              if (!store.has(op.path)) throw `[plugin/not_found] ${op.path}`;
              return { contents: store.get(op.path) };
            case "write":
              if (deniedPath(op.path) || !permitsWrite()) throw `[plugin/denied] ${op.path}`;
              store.set(op.path, op.contents ?? "");
              return {};
            default:
              throw `[plugin/not_implemented] plugin_fs ${op.op}`;
          }
        });

        // ── load the synthetic plugin through the no-eval loader; give it a REAL brokered adapter ──
        define.installDefine();
        await new Promise<void>((resolve, reject) => {
          const s = document.createElement("script");
          s.src = `/__plugin/${id}/main.js`;
          s.onload = () => resolve();
          s.onerror = () => reject(new Error(`failed to load ${id}`));
          document.head.appendChild(s);
        });

        const adapter = new VaultAdapter({ token: TOKEN, basePath: BASE });
        const app = { vault: { adapter } };
        const runtime = {
          obsidian: () => shimIndex.obsidianModule(id),
          nodePolyfill: builtins.createNodePolyfills(),
          electronShim: builtins.electronShim,
        };
        const host = { token: TOKEN, pluginId: id, addCommand: (c: { id: string }) => () => void c };
        const manifest = { id, name: "FS Writer", version: "1.0.0", minAppVersion: "1.13.0", author: "test", description: "synthetic grant fixture" };
        const result = await activate(id, manifest as never, {
          app: app as never,
          require: requireFor(id, runtime as never),
          host: host as never,
        });
        const plugin = result.plugin as unknown as { writeNote(p: string, t: string): Promise<string>; lastError: string | null };

        // (1) GRANTED: the write lands and the bytes are stored verbatim.
        const granted = await plugin.writeNote(note, "granted write v1");
        const afterGrant = store.get(note);

        // (2) REVOKE the fs grant, then attempt the SAME write with new bytes.
        grant.allowVault = false;
        const revoked = await plugin.writeNote(note, "SHOULD NOT PERSIST v2");
        const afterRevoke = store.get(note);
        const lastError = plugin.lastError;

        result.dispose();
        return {
          status: result.status,
          granted,
          afterGrant,
          revoked,
          afterRevoke,
          lastError,
          violations: (window as unknown as { __violations: string[] }).__violations,
        };
      },
      [SYNTHETIC_ID, NOTE, SYNTHETIC_SRC] as const,
    );

    // The synthetic plugin loaded under the shipping CSP with zero policy violations (no-eval, D-02).
    expect(out.status).toBe("loaded");
    expect(out.violations).toEqual([]);
    expect(errors, `page errors: ${errors.join(" | ")}`).toEqual([]);

    // GRANTED: the write succeeded and persisted.
    expect(out.granted).toBe("ok");
    expect(out.afterGrant).toBe("granted write v1");

    // REVOKED: the SAME write is denied with a clear error...
    expect(out.revoked).toBe("denied");
    expect(out.lastError, "the broker must return a clear denial error").toMatch(/denied/i);
    // ...and the stored bytes did NOT change — a revoked grant cannot be bypassed (D-05/D-06).
    expect(out.afterRevoke, "a revoked fs grant must produce NO file change").toBe("granted write v1");
  });
});
