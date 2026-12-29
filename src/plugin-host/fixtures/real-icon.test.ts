// obsidian-icon-folder (Iconize) 2.14.7 end-to-end proof (05-17 Task 2, PLGN-05, D-10/D-12/D-13).
//
// icon-folder is recorded `partial`: its SUPPORTED surface works, and the one open-ended, double-
// drawing feature — the private file-explorer DOM facade — is honestly DEFERRED (D-10) and fails
// loudly rather than half-working. This suite proves both halves against the pinned fixture:
//
//   SUPPORTED (proven here):
//     • the UNMODIFIED 2.14.7 bundle loads and `onload()` completes (status "loaded");
//     • it registers a settings tab, markdown post-processors (in-note icons), an EditorSuggest and
//       editor extensions (editor-title icons, reading editorInfoField/editorLivePreviewField, 05-12);
//     • `getIcon`/`getIconIds` render bundled SVGs; `requireApiVersion('1.7.2')` is true and
//       `loadIfDeferred()` resolves (1.7.2 deferred-views compat extension);
//     • `app.internalPlugins.getPluginById('file-explorer'|'bookmarks')` returns `{ enabled: true }`
//       (the sanctioned compat extension, 05-11/05-17);
//     • `requestUrl` (icon-pack download) routes through the `plugin_http` broker carrying the
//       activation token (D-07 — SSRF/DNS-pinned + host allow-list + `net` grant in Rust).
//
//   DEFERRED (D-10 — proven to fail LOUDLY, not silently):
//     • the private explorer-DOM members (`leaf.view.fileItems[path]`, `leaf.tabHeaderInnerIconEl`)
//       throw `UnsupportedApiError`; and because Lattice exposes no Obsidian `file-explorer` view
//       leaf, icon-folder's explorer-injection path finds no leaf and no-ops (no double-draw with
//       Lattice's native explorer, which already draws folder icons).
//
// Fixture: fixtures/plugins/real/obsidian-icon-folder/main.js (gitignored; fetched + sha256-verified
// by `node scripts/fetch-plugin-fixtures.mjs --from-vault ~/Obsidian/hireEz-vault/.obsidian/plugins`,
// D-12 — plugin code dir ONLY, never any note/vault content). Absent fixture => this suite SKIPS.
//
// NOTE (host sinks): Lattice's reading view / editor do not yet AUTO-invoke registered markdown
// post-processors or editor suggests (those PluginHost sinks are unwired in the convergence host,
// owned by a later integration plan). So in-note icons and the suggester are proven at the
// shim-mechanism level — the plugin registers them and the icon primitives render — not via an
// auto-driven reading view. This is NOT the D-10 explorer facade; it is recorded honestly in the
// 05-17 SUMMARY / deferred-items.md.
import type { App, PluginManifest } from "obsidian";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import expectations from "./compat-expectations.json";
import { BufferStore } from "../../app/BufferStore";
import { Workspace } from "../../app/Workspace";
import type { MetadataCache } from "../../model/MetadataCache";
import { Vault } from "../../model/Vault";
import { FakeBackend } from "../../model/testing-backend";
import type { HttpReq } from "../../ipc/plugins";
import { installMockIpc, registerMockCommand } from "../../testing/mock-ipc";
import { defineRealFactory, readRealFixture } from "../../testing/plugin-fixture-loader";
import { installPluginBrokerMocks, type BrokerVault } from "../../testing/plugin-broker-mock";
import { obsidianModule } from "../obsidian-shim/index";
import { Plugin } from "../obsidian-shim/plugin";
import { explorerDomFacade, EXPLORER_DOM_MEMBERS } from "../obsidian-shim/compat-extensions";
import { UnsupportedApiError } from "../obsidian-shim/unsupported";
import { CURATED_API_VERSION, curatedById } from "../manifest/curated";
import { buildActivation } from "../bootstrap";

const ID = "obsidian-icon-folder";
const flush = async (): Promise<void> => { for (let i = 0; i < 10; i++) await new Promise((r) => setTimeout(r, 0)); };

/** A BrokerVault whose `.obsidian/icons` dir is empty (fresh vault — no icon packs installed). */
function brokerVault(): BrokerVault {
  const files = new Map<string, string>();
  return {
    has: (p) => files.has(p),
    read: (p) => files.get(p) ?? "",
    put: (p, c) => void files.set(p, c),
    remove: (p) => void files.delete(p),
    rename: () => {},
  };
}

// ─── cheap always-run invariant (no fixture needed): the committed expectation is `partial`. ────────
describe("obsidian-icon-folder compat expectation", () => {
  it("is recorded `partial` with the explorer-facade-deferred reason (D-10) against its D-12 sha256", () => {
    const e = (expectations as Record<string, { status?: string; sha256?: string; api?: string; proven?: unknown; reasons?: string[] }>)[ID];
    expect(e?.status).toBe("partial");
    expect(e?.sha256).toBe(curatedById(ID)?.sha256);
    expect(e?.api).toBe(CURATED_API_VERSION);
    expect(e?.proven).toBe("05-17");
    const reasons = (e?.reasons ?? []).join(" | ").toLowerCase();
    expect(reasons).toContain("file-explorer");
    expect(reasons).toContain("d-10");
    // The curated TS manifest agrees the target is `partial`.
    expect(curatedById(ID)?.compat).toBe("partial");
  });
});

const fixture = readRealFixture(ID);
if (!fixture.present) {
  // eslint-disable-next-line no-console
  console.warn(
    `[real-icon] SKIP: ${ID} fixture absent. Fetch it with:\n` +
      `  node scripts/fetch-plugin-fixtures.mjs --from-vault ~/Obsidian/hireEz-vault/.obsidian/plugins\n` +
      `(copies ONLY the .obsidian/plugins/<id> code dir, sha256-pinned, gitignored).`,
  );
}

// Capture what the plugin registers via the Plugin lifecycle (the PluginHost post-processor / suggest
// sinks are not auto-driven yet — see the file header — so we observe registration at the base class).
interface Captured {
  postProcessors: unknown[];
  editorSuggests: unknown[];
  editorExtensions: unknown[];
}

// Dispose every activation after each test so icon-folder's background work (MutationObserver, event
// handlers, timers) stops — otherwise an undisposed, still-live plugin can reject a stray async task
// after the test completes (a flaky unhandled rejection). The dispose() root reverses the Component
// stack (loader/activate.ts), which is the kill substrate.
const disposers: Array<() => void> = [];
afterEach(() => {
  while (disposers.length) disposers.pop()!();
});

async function activateIcon(): Promise<{
  activation: Awaited<ReturnType<typeof buildActivation>>;
  captured: Captured;
  ws: Workspace;
  httpCalls: Array<{ token: string; req: HttpReq }>;
  token: string;
}> {
  installMockIpc();
  // Fresh install: loadData() must return null (data.json absent) so icon-folder uses DEFAULT_SETTINGS
  // then migrates + saves back to data.json via plugin_data (NEVER a note — proven by bytes-stable).
  const brokers = installPluginBrokerMocks({ vault: brokerVault() });

  // The icon-pack download broker (D-07): routes requestUrl; enforces the `net` grant + host
  // allow-list in Rust (mirrored here — a disallowed host throws, never a silent success).
  const httpCalls: Array<{ token: string; req: HttpReq }> = [];
  registerMockCommand("plugin_http", (args) => {
    const token = args.token as string;
    const req = args.req as HttpReq;
    httpCalls.push({ token, req });
    if (req.url.includes("evil.example")) throw `[plugin/denied] host not in allow-list`;
    return { status: 200, headers: [["content-type", "application/json"]], body: '{"pack":"lucide"}' };
  });

  const backend = new FakeBackend({ "Notes/a.md": "# A\n\n:LiBook: hello\n" });
  const vault = new Vault(backend);
  await vault.load();
  const buffers = new BufferStore(vault, () => []);
  const ws = new Workspace(vault, buffers);

  const captured: Captured = { postProcessors: [], editorSuggests: [], editorExtensions: [] };
  const origPP = Plugin.prototype.registerMarkdownPostProcessor;
  const origES = Plugin.prototype.registerEditorSuggest;
  const origEE = Plugin.prototype.registerEditorExtension;
  Plugin.prototype.registerMarkdownPostProcessor = function (pp, order) { captured.postProcessors.push(pp); return origPP.call(this, pp, order); };
  Plugin.prototype.registerEditorSuggest = function (es) { captured.editorSuggests.push(es); return origES.call(this, es); };
  Plugin.prototype.registerEditorExtension = function (ee) { captured.editorExtensions.push(ee); return origEE.call(this, ee); };

  const m = fixture.manifest ?? {};
  const manifest = {
    id: ID,
    name: String(m.name ?? "Iconize"),
    version: String(m.version ?? "2.14.7"),
    minAppVersion: String(m.minAppVersion ?? "0.9.12"),
    author: String(m.author ?? "Florian Woelki"),
    description: String(m.description ?? ""),
  } as PluginManifest;

  try {
    defineRealFactory(ID, fixture.mainBytes!);
    const activation = await buildActivation({
      id: ID,
      manifest,
      ws,
      vault,
      metadataCache: {} as MetadataCache,
      token: brokers.token,
      basePath: brokers.basePath,
    });
    ws.setLayoutReady();
    await flush();
    if (typeof activation.result.dispose === "function") disposers.push(() => activation.result.dispose());
    return { activation, captured, ws, httpCalls, token: brokers.token };
  } finally {
    Plugin.prototype.registerMarkdownPostProcessor = origPP;
    Plugin.prototype.registerEditorSuggest = origES;
    Plugin.prototype.registerEditorExtension = origEE;
  }
}

(fixture.present ? describe : describe.skip)("real obsidian-icon-folder end-to-end (Iconize 2.14.7)", () => {
  beforeEach(() => {
    // jsdom lacks some DOM APIs plugins reach for; keep activation robust without masking shim gaps.
    const g = globalThis as unknown as { requestAnimationFrame?: (cb: FrameRequestCallback) => number };
    if (typeof g.requestAnimationFrame === "undefined") g.requestAnimationFrame = (cb) => setTimeout(() => cb(Date.now()), 0) as unknown as number;
  });

  it("re-hashes to the pinned D-12 sha256 (the only artifact that loads)", () => {
    expect(fixture.sha256).toBe(curatedById(ID)?.sha256);
  });

  it("the UNMODIFIED bundle loads and onload() completes (status loaded, no rethrow)", async () => {
    const { activation } = await activateIcon();
    expect(activation.result.status).toBe("loaded");
    expect(activation.result.error).toBeUndefined();
    expect(activation.result.plugin).toBeDefined();
  });

  it("registers its settings tab and the tab renders DOM via display()", async () => {
    const { activation } = await activateIcon();
    expect(activation.settingTabs.length).toBeGreaterThanOrEqual(1);
    const tab = activation.settingTabs[0] as unknown as { display(): void; containerEl: HTMLElement };
    tab.display();
    // The settings tab built real DOM (Setting rows / inputs) into its container.
    expect(tab.containerEl.childElementCount).toBeGreaterThan(0);
  });

  it("registers in-note icon post-processors, an EditorSuggest, and editor-title extensions", async () => {
    const { captured } = await activateIcon();
    // In-note icons (registerMarkdownPostProcessor) + the suggester (registerEditorSuggest) + the
    // editor-title icon extension (registerEditorExtension, reads editorInfoField/LivePreviewField).
    expect(captured.postProcessors.length).toBeGreaterThanOrEqual(1);
    expect(captured.editorSuggests.length).toBeGreaterThanOrEqual(1);
    expect(captured.editorExtensions.length).toBeGreaterThanOrEqual(1);
    // The in-note icon mechanism is a real callable post-processor (we do NOT drive icon-folder's own
    // async internals here — its MutationObserver/async icon loading is the plugin's concern; the icon
    // RENDERING primitive it relies on is proven separately below via getIcon's SVG-DOM output).
    expect(typeof captured.postProcessors[0]).toBe("function");
  });

  it("getIcon/getIconIds render bundled SVG icons (SVG DOM, no HTML sink)", async () => {
    await activateIcon();
    const ob = obsidianModule(ID) as unknown as { getIcon(id: string): SVGElement | null; getIconIds(): string[] };
    const ids = ob.getIconIds();
    expect(ids.length).toBeGreaterThan(0);
    const svg = ob.getIcon(ids[0]!);
    expect(svg).not.toBeNull();
    expect(svg!.tagName.toLowerCase()).toBe("svg");
  });

  it("requireApiVersion('1.7.2') is true and the obsidian module exposes the deferred-views era", async () => {
    await activateIcon();
    const ob = obsidianModule(ID) as unknown as { requireApiVersion(v: string): boolean };
    expect(ob.requireApiVersion("1.7.2")).toBe(true);
    expect(ob.requireApiVersion("1.14.4")).toBe(true);
    expect(ob.requireApiVersion("2.0.0")).toBe(false);
  });

  it("app.internalPlugins.getPluginById reports file-explorer/bookmarks enabled (compat extension)", async () => {
    const { activation } = await activateIcon();
    const app = activation.app as unknown as App & { internalPlugins: { getPluginById(id: string): { enabled: boolean } } };
    expect(app.internalPlugins.getPluginById("file-explorer")).toEqual({ enabled: true });
    expect(app.internalPlugins.getPluginById("bookmarks")).toEqual({ enabled: true });
    expect(app.internalPlugins.getPluginById("workspaces")).toEqual({ enabled: false });
  });

  it("requestUrl (icon-pack download) routes through the plugin_http broker carrying the token (D-07)", async () => {
    const { token, httpCalls } = await activateIcon();
    // createApp registered a token-bound requestUrl into the obsidian module for this activation.
    const ob = obsidianModule(ID) as unknown as { requestUrl(req: { url: string; headers?: Record<string, string> }): Promise<{ status: number; text: string }> };
    const resp = await ob.requestUrl({ url: "https://cdn.jsdelivr.net/lucide.json", headers: { Accept: "application/json" } });
    expect(resp.status).toBe(200);
    expect(resp.text).toContain("lucide");
    expect(httpCalls.length).toBeGreaterThanOrEqual(1);
    const last = httpCalls[httpCalls.length - 1]!;
    expect(last.token).toBe(token); // identity is the Rust-minted token (D-05), never a JS id
    expect(last.req.url).toBe("https://cdn.jsdelivr.net/lucide.json");
    // A host outside the per-plugin allow-list is DENIED by the broker (SSRF gate, D-07).
    await expect(ob.requestUrl({ url: "https://evil.example/x" })).rejects.toBeTruthy();
  });

  it("DEFERRED (D-10): the private explorer-DOM facade fails LOUDLY, and activation injects no explorer icons", async () => {
    const { ws } = await activateIcon();
    // The undocumented explorer-DOM members throw UnsupportedApiError (not a silent half-facade).
    const facade = explorerDomFacade();
    for (const member of EXPLORER_DOM_MEMBERS) {
      expect(() => (facade as unknown as Record<string, unknown>)[member]).toThrow(UnsupportedApiError);
    }
    // Lattice exposes no Obsidian `file-explorer` view leaf, so icon-folder's explorer-injection path
    // finds no leaf and no-ops — it never reaches the private DOM, and it does not double-draw over
    // Lattice's native explorer (which already draws folder icons).
    expect(ws.getLeavesOfType("file-explorer")).toEqual([]);
  });
});
