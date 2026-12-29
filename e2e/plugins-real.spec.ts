import fs from "node:fs";
import path from "node:path";
import { test, expect, type Page } from "@playwright/test";

// DFE walking skeleton under the REAL WebKit engine + the SHIPPING CSP (05-14 Task 3, PLGN-05).
// Proves the vertical slice Playwright adds over the jsdom unit: the real engine renders the real
// data-files-editor view in the MAIN pane, edits save, and the plugin's Blob-URL lint worker is
// blocked by `script-src 'self'` (worker-src falls back to script-src; we do NOT add worker-src
// blob: — D-02 / T-05-14-2) while editing still works.

const DFE_ID = "data-files-editor";
const FIXTURE = path.resolve("fixtures/plugins/real", DFE_ID, "main.js");
const MANIFEST_PATH = path.resolve("fixtures/plugins/real", DFE_ID, "manifest.json");
const hasFixture = fs.existsSync(FIXTURE);

// Shipping CSP, mirrored exactly (01-16 mermaid precedent) + the dev harness's same-origin fetches
// and Vite HMR socket. Crucially NO `worker-src` is added, so the Blob-URL lint worker is refused.
const conf = JSON.parse(fs.readFileSync("src-tauri/tauri.conf.json", "utf8"));
const csp = Object.entries({ ...conf.app.security.csp, "connect-src": "'self' ws://localhost:1420" })
  .map(([k, v]) => `${k} ${v}`)
  .join("; ");

const DATA_FILE = "data/sample.json";
const SEED_JSON = '{\n  "hello": "world",\n  "n": 1\n}\n';

const manifest = hasFixture
  ? (() => {
      const m = JSON.parse(fs.readFileSync(MANIFEST_PATH, "utf8"));
      return {
        id: DFE_ID,
        name: m.name ?? "Data Files Editor",
        version: m.version ?? "1.4.0",
        minAppVersion: m.minAppVersion ?? "0.15.0",
        author: m.author ?? "ZukTol",
        description: m.description ?? "",
      };
    })()
  : null;

async function openAndActivate(page: Page): Promise<{ status: string }> {
  // Mirror the shipping CSP onto the harness document.
  await page.route("**/harness.html", async (route) => {
    const res = await route.fetch();
    await route.fulfill({ response: res, headers: { ...res.headers(), "content-security-policy": csp } });
  });
  // Serve the hash-pinned plugin bytes as a SAME-ORIGIN script that calls __latticeDefine — the
  // faithful stand-in for the Rust lattice-plugin:// scheme (the bytes are read in the Node context).
  const bytes = fs.readFileSync(FIXTURE, "utf8");
  await page.route(`**/__plugin/${DFE_ID}/main.js`, async (route) => {
    const wrapped =
      `window.__latticeDefine(${JSON.stringify(DFE_ID)}, function(module, exports, require, process, ` +
      `Buffer, global, setImmediate, __dirname, __filename) {\n${bytes}\n});\n`;
    await route.fulfill({ status: 200, contentType: "application/javascript", body: wrapped });
  });

  await page.addInitScript(
    ([file, text]) => {
      (window as unknown as { __violations: string[] }).__violations = [];
      document.addEventListener("securitypolicyviolation", (e) => {
        (window as unknown as { __violations: string[] }).__violations.push(`${e.violatedDirective} ${e.blockedURI}`);
      });
      window.__SEED__ = [{ path: file, text }];
    },
    [DATA_FILE, SEED_JSON] as const,
  );

  await page.goto("/harness.html");
  await page.getByRole("button", { name: "Open vault" }).click();
  return page.evaluate(
    ([id, p, m]) => window.__activatePlugin({ id, path: p, manifest: m as unknown as Parameters<typeof window.__activatePlugin>[0]["manifest"] }),
    [DFE_ID, DATA_FILE, manifest] as const,
  );
}

test.describe("data-files-editor end-to-end (real WebKit, shipping CSP)", () => {
  test.skip(!hasFixture, `fixture absent: run \`node scripts/fetch-plugin-fixtures.mjs --from-vault ~/Obsidian/hireEz-vault/.obsidian/plugins\``);

  test("renders the DFE view in the main pane and edits save; lint Blob-worker is blocked by CSP", async ({ page }) => {
    const errors: string[] = [];
    page.on("pageerror", (e) => errors.push(e.message));

    const result = await openAndActivate(page);
    expect(result.status).toBe("loaded");

    // The plugin's OWN view is hosted in the main pane: a CodeMirror editing surface inside the
    // PluginViewHost (DFE builds `.datafile-source-view.mod-cm6` with a CM6 editor).
    const host = page.locator('[data-testid="plugin-view-host"]');
    await expect(host).toBeVisible();
    await expect(host.locator(".cm-editor")).toBeVisible({ timeout: 10000 });
    await expect(host.locator(".datafile-source-view")).toHaveCount(1);

    // The opened file's bytes round-tripped into the view.
    await expect(host.locator(".cm-content")).toContainText('"hello"');

    // Edit + save: type into the editor, then wait past DFE's 2s requestSave debounce.
    await host.locator(".cm-content").click();
    await page.keyboard.type('{"edited":true}');
    await expect.poll(() => page.evaluate(() => window.__memvault.writeCount()), { timeout: 8000 }).toBeGreaterThan(0);
    expect(await page.evaluate((p) => window.__memvault.text(p), DATA_FILE)).toContain("edited");

    // Lint degradation: a blob: Worker (the exact mechanism DFE's linter uses) is refused under the
    // shipping CSP. Prove it deterministically with a probe, independent of DFE's internal catch.
    const workerBlocked = await page.evaluate(() => {
      try {
        const url = URL.createObjectURL(new Blob(["self.onmessage=()=>{}"], { type: "text/javascript" }));
        const w = new Worker(url);
        w.terminate();
        return false; // not blocked
      } catch {
        return true; // CSP refused the blob worker
      }
    });
    const violations = await page.evaluate(() => (window as unknown as { __violations: string[] }).__violations);
    const workerViolation = violations.some((v) => /worker-src|script-src|blob:/.test(v));
    // Either the constructor threw, or a CSP violation for the blob/worker was recorded — the lint
    // worker cannot run. (At least one holds in WebKit under script-src 'self'.)
    expect(workerBlocked || workerViolation).toBe(true);

    // Editing still worked (asserted above) — the plugin degraded gracefully, not crashed.
    expect(errors.filter((e) => !/worker|blob/i.test(e))).toEqual([]);
  });
});

// project-manager (dotpm) under the REAL WebKit engine + shipping CSP (05-15 Task 2, PLGN-05). The
// jsdom unit (src/plugin-host/fixtures/real-pm.test.ts) proves the functional slice; this adds the
// real-engine proof that PM activates and one of its 6 ItemViews renders in the main pane. NOTE: the
// Temporal-fallback claim does NOT rest on this spec — Playwright's bundled WebKit HAS Temporal, so
// it would exercise the WRONG path; the authoritative Temporal-ABSENT proof is the 05-01 app
// --plugin-selftest in the system WKWebView. Here we only assert general UI (a PM view renders).
const PM_ID = "project-manager";
const PM_FIXTURE = path.resolve("fixtures/plugins/real", PM_ID, "main.js");
const PM_MANIFEST_PATH = path.resolve("fixtures/plugins/real", PM_ID, "manifest.json");
const hasPmFixture = fs.existsSync(PM_FIXTURE);

const pmManifest = hasPmFixture
  ? (() => {
      const m = JSON.parse(fs.readFileSync(PM_MANIFEST_PATH, "utf8"));
      return {
        id: PM_ID,
        name: m.name ?? "dotpm",
        version: m.version ?? "2.5.2",
        minAppVersion: m.minAppVersion ?? "1.13.0",
        author: m.author ?? "dotpm",
        description: m.description ?? "",
      };
    })()
  : null;

const PM_NOTE = "Projects/Launch.md";
const PM_SEED = "---\ntitle: Launch\nstatus: open\n---\n\n# Launch\n\n- [ ] first task\n";

test.describe("project-manager end-to-end (real WebKit, shipping CSP)", () => {
  test.skip(!hasPmFixture, `fixture absent: run \`node scripts/fetch-plugin-fixtures.mjs --from-vault ~/Obsidian/hireEz-vault/.obsidian/plugins\``);

  test("activates under the shipping CSP and renders one of its ItemViews", async ({ page }) => {
    const errors: string[] = [];
    page.on("pageerror", (e) => errors.push(e.message));

    await page.route("**/harness.html", async (route) => {
      const res = await route.fetch();
      await route.fulfill({ response: res, headers: { ...res.headers(), "content-security-policy": csp } });
    });
    const bytes = fs.readFileSync(PM_FIXTURE, "utf8");
    await page.route(`**/__plugin/${PM_ID}/main.js`, async (route) => {
      const wrapped =
        `window.__latticeDefine(${JSON.stringify(PM_ID)}, function(module, exports, require, process, ` +
        `Buffer, global, setImmediate, __dirname, __filename) {\n${bytes}\n});\n`;
      await route.fulfill({ status: 200, contentType: "application/javascript", body: wrapped });
    });

    await page.addInitScript(
      ([file, text]) => {
        (window as unknown as { __violations: string[] }).__violations = [];
        document.addEventListener("securitypolicyviolation", (e) => {
          (window as unknown as { __violations: string[] }).__violations.push(`${e.violatedDirective} ${e.blockedURI}`);
        });
        window.__SEED__ = [{ path: file, text }];
      },
      [PM_NOTE, PM_SEED] as const,
    );

    await page.goto("/harness.html");
    await page.getByRole("button", { name: "Open vault" }).click();

    // Activate WITHOUT opening a markdown file (pass a non-existent path) so the PM ItemView we open
    // next becomes the VISIBLE main-pane view rather than sitting behind the editor. The note is still
    // seeded in the vault so PM's metadataCache/data paths have real content.
    const result = await page.evaluate(
      ([id, p, m]) =>
        window.__activatePlugin({ id, path: p, manifest: m as unknown as Parameters<typeof window.__activatePlugin>[0]["manifest"] }),
      [PM_ID, "__no-open__.md", pmManifest] as const,
    );
    expect(result.status).toBe("loaded");
    // PM registers its 6 ItemViews (table/Gantt/kanban/…) under the real engine.
    expect(result.viewTypes.length).toBe(6);

    // Open the first registered ItemView: it renders as a hosted view in the main pane.
    await page.evaluate((type) => window.__openView!(type), result.viewTypes[0]);
    const host = page.locator('[data-testid="plugin-view-host"]');
    await expect(host).toBeVisible({ timeout: 10000 });

    // No fatal page error (a Temporal-absent crash, a shim loud-fail at load, etc.). WebKit HAS
    // Temporal, so PM uses native Temporal here — the bundled-fallback path is proven by the selftest.
    expect(errors).toEqual([]);
  });
});

// obsidian-git under the REAL WebKit engine + shipping CSP (05-16 Task 2, PLGN-05, D-08/D-13). This
// adds what jsdom cannot: the UNMODIFIED 2.41.1 bundle loads in the system engine with the Node
// builtins polyfilled (fs/child_process/path/os/util/events/Buffer/process), selects its SimpleGit
// path (Platform.isDesktopApp=true), and drives status + commit against a REAL temp git repo through
// the plugin_exec bridge. git spawns are delegated to a real git runner exposed to the page; the
// authoritative status/stage/commit/push/pull proof is the jsdom unit (src/.../real-git.test.ts).
import { execFileSync as gitExecSync, spawn as gitSpawn } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync as gitWrite } from "node:fs";
import { tmpdir } from "node:os";

const GIT_ID = "obsidian-git";
const GIT_FIXTURE = path.resolve("fixtures/plugins/real", GIT_ID, "main.js");
const GIT_MANIFEST_PATH = path.resolve("fixtures/plugins/real", GIT_ID, "manifest.json");
const SYS_GIT = "/usr/bin/git";
const hasGitFixture = fs.existsSync(GIT_FIXTURE);
const sysGitOk = (() => {
  try {
    gitExecSync(SYS_GIT, ["--version"], { stdio: "ignore" });
    return true;
  } catch {
    return false;
  }
})();

const gitManifest = hasGitFixture
  ? (() => {
      const m = JSON.parse(fs.readFileSync(GIT_MANIFEST_PATH, "utf8"));
      return {
        id: GIT_ID,
        name: m.name ?? "Git",
        version: m.version ?? "2.41.1",
        minAppVersion: m.minAppVersion ?? "1.13.0",
        author: m.author ?? "Vinzent",
        description: m.description ?? "",
      };
    })()
  : null;

/** Run git in `repo` and capture output — the real runner the harness bridges plugin_exec to. */
function runRealGit(repo: string, program: string, args: string[]): Promise<{ code: number | null; stdout: string; stderr: string }> {
  return new Promise((resolve) => {
    const child = gitSpawn(SYS_GIT, args, {
      cwd: repo,
      env: { PATH: "/usr/bin:/bin:/usr/local/bin:/opt/homebrew/bin", HOME: repo, GIT_TERMINAL_PROMPT: "0", GIT_CONFIG_NOSYSTEM: "1", GIT_CONFIG_GLOBAL: "/dev/null", LANG: "C" },
    });
    let stdout = "";
    let stderr = "";
    child.stdout?.on("data", (c) => (stdout += c.toString("utf8")));
    child.stderr?.on("data", (c) => (stderr += c.toString("utf8")));
    child.on("close", (code) => resolve({ code, stdout, stderr }));
    child.on("error", () => resolve({ code: 1, stdout, stderr: "spawn error" }));
  });
}

test.describe("obsidian-git end-to-end (real WebKit, shipping CSP, system git)", () => {
  test.skip(!hasGitFixture || !sysGitOk, `fixture absent or git missing: run \`node scripts/fetch-plugin-fixtures.mjs --from-vault ~/Obsidian/hireEz-vault/.obsidian/plugins\``);

  let repo: string;
  test.beforeAll(() => {
    repo = mkdtempSync(path.join(tmpdir(), "lattice-e2e-git-"));
    const g = (...a: string[]): void => void gitExecSync(SYS_GIT, a, { cwd: repo, stdio: "ignore" });
    g("init", "-b", "main");
    g("config", "user.name", "Lattice E2E");
    g("config", "user.email", "e2e@lattice.local");
    g("config", "commit.gpgsign", "false");
    gitWrite(path.join(repo, "README.md"), "# Vault\n");
    g("add", "README.md");
    g("commit", "-m", "initial");
  });
  test.afterAll(() => {
    if (repo) rmSync(repo, { recursive: true, force: true });
  });

  test("loads under the real engine, selects SimpleGit, and drives status + commit via plugin_exec", async ({ page }) => {
    const errors: string[] = [];
    page.on("pageerror", (e) => errors.push(e.message));

    // Expose the REAL git runner; the harness plugin_exec mock bridges obsidian-git's spawns to it.
    await page.exposeFunction("__gitExec", (program: string, args: string[]) => runRealGit(repo, program, args));

    await page.route("**/harness.html", async (route) => {
      const res = await route.fetch();
      await route.fulfill({ response: res, headers: { ...res.headers(), "content-security-policy": csp } });
    });
    const bytes = fs.readFileSync(GIT_FIXTURE, "utf8");
    await page.route(`**/__plugin/${GIT_ID}/main.js`, async (route) => {
      const wrapped =
        `window.__latticeDefine(${JSON.stringify(GIT_ID)}, function(module, exports, require, process, ` +
        `Buffer, global, setImmediate, __dirname, __filename) {\n${bytes}\n});\n`;
      await route.fulfill({ status: 200, contentType: "application/javascript", body: wrapped });
    });

    await page.addInitScript(() => {
      (window as unknown as { __violations: string[] }).__violations = [];
      document.addEventListener("securitypolicyviolation", (e) => {
        (window as unknown as { __violations: string[] }).__violations.push(`${e.violatedDirective} ${e.blockedURI}`);
      });
      window.__SEED__ = [{ path: "note.md", text: "seed\n" }];
    });

    await page.goto("/harness.html");
    await page.getByRole("button", { name: "Open vault" }).click();

    const result = await page.evaluate(
      ([id, m]) => window.__activatePlugin({ id, path: "__no-open__.md", manifest: m as unknown as Parameters<typeof window.__activatePlugin>[0]["manifest"], git: true }),
      [GIT_ID, gitManifest] as const,
    );
    // The unmodified bundle loaded under the REAL WebKit engine with the Node builtins polyfilled.
    expect(result.status).toBe("loaded");

    // useSimpleGit === Platform.isDesktopApp === true, and setGitInstance() wires simple-git (its
    // `git --version` / config run through the plugin_exec bridge to real git).
    await expect
      .poll(async () => page.evaluate(() => {
        const p = window.__gitPlugin as { useSimpleGit?: boolean; gitManager?: { git?: unknown } } | undefined;
        return !!(p && p.useSimpleGit === true && p.gitManager && p.gitManager.git);
      }), { timeout: 15000 })
      .toBe(true);

    // STATUS through the bundle -> simple-git -> plugin_exec bridge -> real git: an untracked file shows.
    gitWrite(path.join(repo, "wip.md"), "work in progress\n");
    const statusText = await page.evaluate(async () => {
      const p = window.__gitPlugin as { gitManager: { status(): Promise<unknown> } };
      return JSON.stringify(await p.gitManager.status());
    });
    expect(statusText).toContain("wip.md");

    // COMMIT through the bundle: stage a new file in Node, then commit via gitManager; assert the
    // real repo advanced. (commit() runs checkAuthorInfo() + git commit through the broker bridge.)
    gitWrite(path.join(repo, "e2e.md"), "e2e change\n");
    gitExecSync(SYS_GIT, ["add", "e2e.md"], { cwd: repo });
    const committed = await page.evaluate(async () => {
      const p = window.__gitPlugin as { gitManager: { commit(o: { message: string }): Promise<unknown> } };
      try {
        await p.gitManager.commit({ message: "e2e commit via obsidian-git" });
        return "ok";
      } catch (e) {
        return `ERR: ${e instanceof Error ? e.message : String(e)}`;
      }
    });
    expect(committed).toBe("ok");
    const log = gitExecSync(SYS_GIT, ["log", "--oneline", "-1"], { cwd: repo }).toString();
    expect(log).toContain("e2e commit via obsidian-git");

    // No fatal engine error (a shim loud-fail at load, a missing Node builtin, a CSP script refusal).
    expect(errors).toEqual([]);
  });
});

// obsidian-icon-folder (Iconize) under the REAL WebKit engine + shipping CSP (05-17 Task 2, PLGN-05,
// D-10/D-12/D-13). The jsdom unit (src/plugin-host/fixtures/real-icon.test.ts) proves the full
// supported surface + the D-10 explorer-facade loud-fail; this adds the real-engine proof that the
// UNMODIFIED 2.14.7 bundle activates under the shipping CSP and its settings tab renders — including
// the SVG-DOM icons (the same getIcon/setIcon primitive the in-note icons use), with NO HTML-string
// sink. The explorer DOM facade is DEFERRED (D-10) and is not exercised here (no file-explorer leaf).
const ICON_ID = "obsidian-icon-folder";
const ICON_FIXTURE = path.resolve("fixtures/plugins/real", ICON_ID, "main.js");
const ICON_MANIFEST_PATH = path.resolve("fixtures/plugins/real", ICON_ID, "manifest.json");
const hasIconFixture = fs.existsSync(ICON_FIXTURE);

const iconManifest = hasIconFixture
  ? (() => {
      const m = JSON.parse(fs.readFileSync(ICON_MANIFEST_PATH, "utf8"));
      return {
        id: ICON_ID,
        name: m.name ?? "Iconize",
        version: m.version ?? "2.14.7",
        minAppVersion: m.minAppVersion ?? "0.9.12",
        author: m.author ?? "Florian Woelki",
        description: m.description ?? "",
      };
    })()
  : null;

const ICON_NOTE = "Notes/a.md";
const ICON_SEED = "# A\n\n:LiBook: hello\n";

test.describe("obsidian-icon-folder end-to-end (real WebKit, shipping CSP)", () => {
  test.skip(!hasIconFixture, `fixture absent: run \`node scripts/fetch-plugin-fixtures.mjs --from-vault ~/Obsidian/hireEz-vault/.obsidian/plugins\``);

  test("activates under the shipping CSP; its settings tab renders DOM + SVG-DOM icons", async ({ page }) => {
    const errors: string[] = [];
    page.on("pageerror", (e) => errors.push(e.message));

    await page.route("**/harness.html", async (route) => {
      const res = await route.fetch();
      await route.fulfill({ response: res, headers: { ...res.headers(), "content-security-policy": csp } });
    });
    const bytes = fs.readFileSync(ICON_FIXTURE, "utf8");
    await page.route(`**/__plugin/${ICON_ID}/main.js`, async (route) => {
      const wrapped =
        `window.__latticeDefine(${JSON.stringify(ICON_ID)}, function(module, exports, require, process, ` +
        `Buffer, global, setImmediate, __dirname, __filename) {\n${bytes}\n});\n`;
      await route.fulfill({ status: 200, contentType: "application/javascript", body: wrapped });
    });

    await page.addInitScript(
      ([file, text]) => {
        (window as unknown as { __violations: string[] }).__violations = [];
        document.addEventListener("securitypolicyviolation", (e) => {
          (window as unknown as { __violations: string[] }).__violations.push(`${e.violatedDirective} ${e.blockedURI}`);
        });
        window.__SEED__ = [{ path: file, text }];
      },
      [ICON_NOTE, ICON_SEED] as const,
    );

    await page.goto("/harness.html");
    await page.getByRole("button", { name: "Open vault" }).click();

    // Activate without opening the note (the settings tab is what we render next).
    const result = await page.evaluate(
      ([id, m]) => window.__activatePlugin({ id, path: "__no-open__.md", manifest: m as unknown as Parameters<typeof window.__activatePlugin>[0]["manifest"], freshInstall: true }),
      [ICON_ID, iconManifest] as const,
    );
    // The unmodified 2.14.7 bundle loaded under the REAL WebKit engine + shipping CSP.
    expect(result.status).toBe("loaded");

    // Render icon-folder's settings tab under the real engine and inspect the DOM it built.
    const rendered = await page.evaluate(() => {
      const tabs = window.__pluginSettingTabs ?? [];
      if (tabs.length === 0) return { tabs: 0, children: 0, svgs: 0, settingItems: 0 };
      const tab = tabs[0]!;
      tab.display();
      const c = tab.containerEl;
      return {
        tabs: tabs.length,
        children: c.childElementCount,
        svgs: c.querySelectorAll("svg").length,
        settingItems: c.querySelectorAll(".setting-item").length,
      };
    });
    expect(rendered.tabs).toBeGreaterThanOrEqual(1);
    // The settings tab built real controls…
    expect(rendered.settingItems).toBeGreaterThan(0);
    expect(rendered.children).toBeGreaterThan(0);
    // …and rendered icons via the SVG-DOM getIcon/setIcon path (the same primitive the in-note icons
    // use) — proving icon rendering works in the real WebKit engine with no HTML-string sink.
    expect(rendered.svgs).toBeGreaterThan(0);

    // No fatal engine error (a shim loud-fail at load, a CSP script refusal). The explorer DOM facade
    // is deferred (D-10) and never reached — there is no Obsidian file-explorer leaf to inject into.
    expect(errors).toEqual([]);
  });
});
