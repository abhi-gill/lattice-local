import fs from "node:fs";
import path from "node:path";
import { test, expect, type Page } from "@playwright/test";

// Kill-switch under the REAL WebKit engine + the SHIPPING CSP (PLGN-07, 05-19). The jsdom unit tests
// (kill.test.ts / safe-mode.test.ts) prove the teardown logic; this spec adds the vertical slice they
// cannot: that the synthetic `busy-loop` plugin loads through the no-eval loader under the real
// engine with `script-src 'self'` (no `unsafe-eval`, D-02), that the SOFT kill reverses its command,
// and that the HARD kill contract (disable-and-reload) persists `disabled` BEFORE the reload so the
// boot gate keeps the plugin off on the way back up — the only true kill for a sync busy-loop (D-01).
//
// We deliberately do NOT trigger the plugin's actual infinite loop: in a single realm that wedges the
// webview irrecoverably (that is the whole point of D-01), so there would be nothing left to assert.
// We prove the loop's COMMAND is registered (the hang substrate) and the recovery contract instead.

const BUSY = "busy-loop";
const FIXTURE = path.resolve("fixtures/plugins/synthetic", BUSY, "main.js");
const hasFixture = fs.existsSync(FIXTURE);

// Shipping CSP, mirrored exactly (01-16 mermaid precedent) + the dev harness's Vite HMR socket. No
// `unsafe-eval`, no `worker-src` — the plugin loads as a same-origin script or not at all.
const conf = JSON.parse(fs.readFileSync("src-tauri/tauri.conf.json", "utf8"));
const csp = Object.entries({ ...conf.app.security.csp, "connect-src": "'self' ws://localhost:1420" })
  .map(([k, v]) => `${k} ${v}`)
  .join("; ");

const MANIFEST = {
  id: BUSY,
  name: "Busy Loop",
  version: "1.0.0",
  minAppVersion: "1.13.0",
  author: "test",
  description: "synthetic busy-loop kill-switch fixture",
};

async function bootHarness(page: Page): Promise<void> {
  // Mirror the shipping CSP onto the harness document (proves no-eval loading under the real policy).
  await page.route("**/harness.html", async (route) => {
    const res = await route.fetch();
    await route.fulfill({ response: res, headers: { ...res.headers(), "content-security-policy": csp } });
  });
  // Serve the fixture bytes as a SAME-ORIGIN script that calls __latticeDefine — the faithful
  // stand-in for the Rust lattice-plugin:// scheme (the bytes are read in the Node context).
  const bytes = fs.readFileSync(FIXTURE, "utf8");
  await page.route(`**/__plugin/${BUSY}/main.js`, async (route) => {
    const wrapped =
      `window.__latticeDefine(${JSON.stringify(BUSY)}, function(module, exports, require, process, ` +
      `Buffer, global, setImmediate, __dirname, __filename) {\n${bytes}\n});\n`;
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

test.describe("plugin kill-switch (real WebKit, shipping CSP, PLGN-07)", () => {
  test.skip(!hasFixture, `synthetic fixture absent: ${FIXTURE}`);

  test("busy-loop loads CSP-safe; its hang command registers and the soft kill reverses it", async ({ page }) => {
    const errors: string[] = [];
    page.on("pageerror", (e) => errors.push(e.message));
    await bootHarness(page);

    const out = await page.evaluate(async (manifest) => {
      // Dynamic-import the real loader + shim modules from the Vite dev graph (no eval).
      const [define, { activate }, shimIndex, { requireFor }, builtins] = await Promise.all([
        import("/src/plugin-host/loader/define.ts"),
        import("/src/plugin-host/loader/activate.ts"),
        import("/src/plugin-host/obsidian-shim/index.ts"),
        import("/src/plugin-host/require-shim/resolver.ts"),
        import("/src/plugin-host/require-shim/builtins.ts"),
      ]);
      define.installDefine();
      // Load the fixture factory as a same-origin script (CSP script-src 'self' allows it).
      await new Promise<void>((resolve, reject) => {
        const s = document.createElement("script");
        s.src = `/__plugin/busy-loop/main.js`;
        s.onload = () => resolve();
        s.onerror = () => reject(new Error("failed to load busy-loop script"));
        document.head.appendChild(s);
      });

      const commands = new Map<string, unknown>();
      const host = {
        token: "t",
        pluginId: "busy-loop",
        addCommand(c: { id: string }) {
          commands.set(c.id, c);
          return () => commands.delete(c.id);
        },
      };
      const runtime = {
        obsidian: () => shimIndex.obsidianModule("busy-loop"),
        nodePolyfill: builtins.createNodePolyfills(),
        electronShim: builtins.electronShim,
      };
      const result = await activate("busy-loop", manifest as never, {
        app: {} as never,
        require: requireFor("busy-loop", runtime as never),
        host: host as never,
      });

      const before = [...commands.keys()];
      result.dispose(); // SOFT kill: Component-tree unload reverses every tracked effect
      const after = [...commands.keys()];
      return { status: result.status, before, after, violations: (window as unknown as { __violations: string[] }).__violations };
    }, MANIFEST);

    expect(errors, `page errors: ${errors.join(" | ")}`).toEqual([]);
    // The no-eval loader ran the fixture under the shipping CSP with zero policy violations.
    expect(out.violations).toEqual([]);
    expect(out.status).toBe("loaded");
    // The infinite-loop command is registered (the hang substrate)...
    expect(out.before).toContain("busy-loop:busy-loop-hang");
    // ...and the soft kill removed it (the registry is clean).
    expect(out.after).toEqual([]);
  });

  test("disable-and-reload persists disabled BEFORE reload, and the boot gate then skips the plugin", async ({ page }) => {
    await bootHarness(page);

    const out = await page.evaluate(async () => {
      const sm = await import("/src/plugin-host/loader/safe-mode.ts");
      // In-memory stand-in for the Rust-held app-data KV + a reload spy.
      const map = new Map<string, string>();
      const order: string[] = [];
      const deps = {
        getState: (k: string) => Promise.resolve(map.get(k) ?? null),
        setState: (k: string, v: string) => {
          map.set(k, v);
          return Promise.resolve();
        },
        deactivate: async (id: string) => {
          order.push("persist");
          map.set(sm.disabledKey(id), "true"); // mirrors plugin_deactivate persisting disabled first
        },
        reload: () => order.push("reload"),
      };
      await sm.disableAndReload("busy-loop", deps);
      const loadAfter = await sm.shouldLoad("busy-loop", deps);
      return { order, disabled: map.get(sm.disabledKey("busy-loop")), loadAfter };
    });

    // The only true kill for a sync busy-loop: disable is made durable, THEN the realm is torn down.
    expect(out.order).toEqual(["persist", "reload"]);
    expect(out.disabled).toBe("true");
    // On the way back up, the boot gate keeps the plugin off.
    expect(out.loadAfter).toBe(false);
  });
});
