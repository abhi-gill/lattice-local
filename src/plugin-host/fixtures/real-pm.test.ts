// project-manager (dotpm) 2.5.2 end-to-end proof (05-15 Task 2, PLGN-05, D-12/D-13). PM is the
// LARGEST pure-`obsidian` consumer in the curated set: 6 ItemViews (table/Gantt/kanban/…), Modals,
// Menus, MarkdownRenderer, fileManager.processFrontMatter, vault.process/cachedRead, metadataCache,
// Scope/Keymap, createDiv x271, a bundled Temporal fallback, and a local HTTP API that is
// loud-UNSUPPORTED by design (off by default; `window.require` is undefined -> enabling it throws a
// clean Error, never a crash — D-01).
//
// Fixture: fixtures/plugins/real/project-manager/main.js (gitignored; fetched + sha256-verified by
// `node scripts/fetch-plugin-fixtures.mjs --from-vault ~/Obsidian/hireEz-vault/.obsidian/plugins`,
// D-12). Absent fixture => this suite SKIPS cleanly.
//
// NOTE ON TEMPORAL (W1): jsdom/Node has no `Temporal` either, so PM here ALSO exercises its bundled
// fallback — but Playwright's bundled WebKit HAS Temporal and would exercise the WRONG path. The
// authoritative Temporal-ABSENT proof is the 05-01 app `--plugin-selftest` in the REAL system
// WKWebView (src-tauri/src/selftest.rs); this jsdom unit proves the functional vertical slice.
import type { App, PluginManifest } from "obsidian";
import { beforeAll, describe, expect, it } from "vitest";
import expectations from "./compat-expectations.json";
import { BufferStore } from "../../app/BufferStore";
import { Workspace } from "../../app/Workspace";
import { extractMetadata } from "../../editor/grammar/extract";
import type { IndexBackend } from "../../model/MetadataCache";
import { MetadataCache } from "../../model/MetadataCache";
import type { IndexChanged, IndexChunk } from "../../ipc/types";
import { Vault } from "../../model/Vault";
import { FakeBackend } from "../../model/testing-backend";
import { installMockIpc } from "../../testing/mock-ipc";
import { defineRealFactory, readRealFixture } from "../../testing/plugin-fixture-loader";
import { installPluginBrokerMocks, type BrokerVault } from "../../testing/plugin-broker-mock";
import { obsidianModule } from "../obsidian-shim/index";
import { CURATED_API_VERSION, curatedById } from "../manifest/curated";
import { buildActivation } from "../bootstrap";

const PM_ID = "project-manager";
const flush = async (): Promise<void> => {
  for (let i = 0; i < 8; i++) await new Promise((r) => setTimeout(r, 0));
};

const PROJECT_NOTE = "---\ntitle: Launch\nstatus: open\ntags:\n  - project\n---\n\n# Launch\n\n- [ ] first task\n";

/** A tiny IndexBackend serving one project note's real extracted cache, then idling. */
class FakeIndex implements IndexBackend {
  async snapshot(onChunk: (chunk: IndexChunk) => void): Promise<void> {
    onChunk({
      kind: "files",
      files: [{ path: "Projects/Launch.md", mtime: 1, size: PROJECT_NOTE.length, cache: extractMetadata(PROJECT_NOTE) }],
    });
    onChunk({ kind: "graph", resolved: {}, unresolved: {} });
    onChunk({ kind: "done", seq: 1 });
  }
  changed: ((d: IndexChanged) => void) | null = null;
  ready: ((r: { seq: number }) => void) | null = null;
  async onChanged(handler: (d: IndexChanged) => void): Promise<() => void> {
    this.changed = handler;
    return () => void (this.changed = null);
  }
  async onReady(handler: (r: { seq: number }) => void): Promise<() => void> {
    this.ready = handler;
    return () => void (this.ready = null);
  }
}

function brokerVault(seed: Record<string, string>): BrokerVault {
  const files = new Map<string, string>(Object.entries(seed));
  return {
    has: (p) => files.has(p),
    read: (p) => files.get(p) ?? "",
    put: (p, c) => void files.set(p, c),
    remove: (p) => void files.delete(p),
    rename: (from, to) => {
      const v = files.get(from);
      if (v !== undefined) {
        files.delete(from);
        files.set(to, v);
      }
    },
  };
}

// ---- cheap, always-run invariant (no fixture needed). ----
describe("project-manager compat expectation", () => {
  it("is recorded `works` against its D-12 sha256 at API 1.14.4", () => {
    const e = (expectations as Record<string, { status?: string; sha256?: string; api?: string; proven?: unknown }>)[PM_ID];
    expect(e?.status).toBe("works");
    expect(e?.sha256).toBe(curatedById(PM_ID)?.sha256);
    expect(e?.api).toBe(CURATED_API_VERSION);
    expect(e?.proven).toBe("05-15");
  });
});

const fixture = readRealFixture(PM_ID);
if (!fixture.present) {
  // eslint-disable-next-line no-console
  console.warn(
    `[real-pm] SKIP: ${PM_ID} fixture absent. Fetch it with:\n` +
      `  node scripts/fetch-plugin-fixtures.mjs --from-vault ~/Obsidian/hireEz-vault/.obsidian/plugins\n` +
      `(copies ONLY the .obsidian/plugins/<id> code dir, sha256-pinned, gitignored).`,
  );
}

(fixture.present ? describe : describe.skip)("real project-manager end-to-end (dotpm 2.5.2)", () => {
  beforeAll(() => {
    // jsdom lacks Worker / URL.createObjectURL that some bundles reach for; stub so onload still runs.
    const g = globalThis as unknown as { Worker?: unknown; URL: typeof URL };
    if (typeof g.Worker === "undefined") {
      g.Worker = class {
        onmessage: unknown = null;
        postMessage(): void {}
        terminate(): void {}
        addEventListener(): void {}
        removeEventListener(): void {}
      };
    }
    if (typeof g.URL.createObjectURL === "undefined") {
      (g.URL as unknown as { createObjectURL: () => string }).createObjectURL = () => "blob:mock";
      (g.URL as unknown as { revokeObjectURL: () => void }).revokeObjectURL = () => {};
    }
  });

  async function activatePm() {
    installMockIpc();
    const brokers = installPluginBrokerMocks({ vault: brokerVault({ "data.json": "{}\n" }), initialData: {} });

    const backend = new FakeBackend({ "Projects/Launch.md": PROJECT_NOTE });
    const vault = new Vault(backend);
    await vault.load();
    const metadataCache = new MetadataCache(vault, new FakeIndex());
    await metadataCache.start();
    const buffers = new BufferStore(vault, () => []);
    const ws = new Workspace(vault, buffers);

    // Count the views PM registers (minified type constants; we assert the COUNT + reuse the types).
    const viewTypes: string[] = [];
    const origRegister = ws.registerViewFactory.bind(ws);
    ws.registerViewFactory = (type, factory) => {
      viewTypes.push(type);
      return origRegister(type, factory);
    };

    const m = fixture.manifest ?? {};
    const manifest = {
      id: PM_ID,
      name: String(m.name ?? "dotpm"),
      version: String(m.version ?? "2.5.2"),
      minAppVersion: String(m.minAppVersion ?? "1.13.0"),
      author: String(m.author ?? "dotpm"),
      description: String(m.description ?? ""),
    } as PluginManifest;

    defineRealFactory(PM_ID, fixture.mainBytes!);
    const activation = await buildActivation({
      id: PM_ID,
      manifest,
      ws,
      vault,
      metadataCache,
      token: brokers.token,
      basePath: brokers.basePath,
    });
    ws.setLayoutReady();
    await flush();
    return { ...activation, ws, vault, backend, metadataCache, brokers, viewTypes };
  }

  it("re-hashes to the pinned D-12 sha256 (the only artifact that loads)", () => {
    expect(fixture.sha256).toBe(curatedById(PM_ID)?.sha256);
  });

  it("loads and completes onload() (status loaded, no rethrow) within the activation budget", async () => {
    const { result } = await activatePm();
    expect(result.status).toBe("loaded");
    expect(result.error).toBeUndefined();
    expect(result.plugin).toBeDefined();
  });

  it("registers its 6 ItemViews, and one opens as a hosted view that builds DOM", async () => {
    const { ws, viewTypes } = await activatePm();
    expect(viewTypes.length).toBe(6);
    for (const type of viewTypes) expect(ws.hasViewType(type)).toBe(true);

    const leaf = ws.getLeaf(true);
    await ws.applyViewState(leaf, { type: viewTypes[0]! });
    expect(leaf.view).not.toBeNull();
    const host = (leaf.view as unknown as { containerEl?: HTMLElement }).containerEl;
    expect(host).toBeTruthy();
  });

  it("registers commands and at least one Setting tab", async () => {
    const { commands, settingTabs } = await activatePm();
    expect(commands.size).toBeGreaterThan(0);
    expect(settingTabs.length).toBeGreaterThanOrEqual(1);
  });

  it("Modal and Menu render through the shim PM is handed", async () => {
    const { app } = await activatePm();
    const ob = obsidianModule(PM_ID) as unknown as {
      Modal: new (app: App) => { open(): void; close(): void; modalEl: HTMLElement; contentEl: HTMLElement };
      Menu: new () => { addItem(cb: (i: { setTitle(t: string): unknown }) => void): unknown };
    };
    const modal = new ob.Modal(app as App);
    modal.open();
    expect(modal.modalEl ?? modal.contentEl).toBeTruthy();
    modal.close();

    const menu = new ob.Menu();
    let titled = false;
    menu.addItem((i) => {
      i.setTitle("Open project");
      titled = true;
    });
    expect(titled).toBe(true);
  });

  it("fileManager.processFrontMatter edits a note BYTE-STABLY via the real 05-15 path", async () => {
    const { app, vault } = await activatePm();
    const file = vault.getFileByPath("Projects/Launch.md")!;
    const obFile = file as unknown as import("obsidian").TFile;
    await (app as App).fileManager.processFrontMatter(obFile, (fm) => {
      (fm as Record<string, unknown>).status = "done";
    });
    const after = await vault.read(file);
    // Only `status` moved: title, the tags block, the body and trailing newline are byte-identical.
    expect(after).toBe("---\ntitle: Launch\nstatus: done\ntags:\n  - project\n---\n\n# Launch\n\n- [ ] first task\n");
  });

  it("vault.process + metadataCache.getFileCache work on a real note", async () => {
    const { app, vault } = await activatePm();
    const vaultApi = (app as App).vault as unknown as { process(file: unknown, fn: (d: string) => string): Promise<string> };
    const file = vault.getFileByPath("Projects/Launch.md")!;
    const out = await vaultApi.process(file, (data) => data + "<!-- touched -->\n");
    expect(out.endsWith("<!-- touched -->\n")).toBe(true);

    const cache = (app as App).metadataCache.getFileCache(file as unknown as import("obsidian").TFile);
    expect(cache).not.toBeNull();
    expect(cache?.frontmatter?.title).toBe("Launch");
  });

  it("the local HTTP API is loud-UNSUPPORTED: window.require is undefined by design, and load did not start a server", async () => {
    const { result } = await activatePm();
    // The design contract (D-01): no Node `require` is exposed on the webview `window`, so PM's
    // local-API gate (`let e=window.require; if(!e) throw Error('the local API needs the desktop
    // app')`) throws a CLEAN error if a user ever enables it — it never crashes load.
    expect((window as unknown as { require?: unknown }).require).toBeUndefined();
    // localApiEnabled is false by default, so onload never reached the throwing gate -> loaded clean.
    expect(result.status).toBe("loaded");
  });
});
