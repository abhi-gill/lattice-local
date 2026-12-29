// Walking skeleton proof (05-14, PLGN-05): the REAL, hash-pinned data-files-editor 1.4.0 plugin
// loads through the loader -> obsidian-shim -> Workspace view hosting -> plugin_fs stack and runs
// end-to-end in jsdom. This is the first UNMODIFIED Obsidian plugin to run inside Lattice.
//
// Fixture: fixtures/plugins/real/data-files-editor/main.js (gitignored; fetched + sha256-verified by
// `node scripts/fetch-plugin-fixtures.mjs --from-vault ~/Obsidian/hireEz-vault/.obsidian/plugins`,
// D-12). When the fixture is absent (a clean CI before fetch) the real-load suite SKIPS cleanly and
// the runner prints why — the synthetic text-file-view fixture + the owner's manual check cover it.
//
// CSP fidelity (the Blob-URL lint worker refusal, D-02/T-05-14-2) is proven by the real-engine
// Playwright spec (e2e/plugins-real.spec.ts); this jsdom unit proves the functional vertical slice.
import type { App, PluginManifest } from "obsidian";
import { beforeAll, describe, expect, it } from "vitest";
import expectations from "./compat-expectations.json";
import { BufferStore } from "../../app/BufferStore";
import { Workspace } from "../../app/Workspace";
import type { MetadataCache } from "../../model/MetadataCache";
import { Vault } from "../../model/Vault";
import { FakeBackend } from "../../model/testing-backend";
import { installMockIpc } from "../../testing/mock-ipc";
import { defineRealFactory, readRealFixture } from "../../testing/plugin-fixture-loader";
import { installPluginBrokerMocks, type BrokerVault } from "../../testing/plugin-broker-mock";
import { CURATED_API_VERSION, curatedById } from "../manifest/curated";
import { buildActivation } from "../bootstrap";
import { TextFileView } from "../obsidian-shim/view";

const DFE_ID = "data-files-editor";
const flush = async (): Promise<void> => {
  for (let i = 0; i < 5; i++) await new Promise((r) => setTimeout(r, 0));
};

/** An in-memory BrokerVault for adapter.* (plugin_fs); DFE only probes `exists` during this slice. */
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

// ---- cheap, always-run invariant (no fixture needed): the committed expectation is `works`. ----
describe("data-files-editor compat expectation", () => {
  it("is recorded `works` against its D-12 sha256 at API 1.14.4", () => {
    const e = (expectations as Record<string, { status?: string; sha256?: string; api?: string }>)[DFE_ID];
    expect(e?.status ?? e).toBe("works");
    expect(e?.sha256).toBe(curatedById(DFE_ID)?.sha256);
    expect(e?.api).toBe(CURATED_API_VERSION);
  });
});

const fixture = readRealFixture(DFE_ID);
if (!fixture.present) {
  // eslint-disable-next-line no-console
  console.warn(
    `[real-dfe] SKIP: ${DFE_ID} fixture absent. Fetch it with:\n` +
      `  node scripts/fetch-plugin-fixtures.mjs --from-vault ~/Obsidian/hireEz-vault/.obsidian/plugins\n` +
      `(copies ONLY the .obsidian/plugins/<id> code dir, sha256-pinned, gitignored).`,
  );
}

(fixture.present ? describe : describe.skip)("real data-files-editor end-to-end (walking skeleton)", () => {
  beforeAll(() => {
    // jsdom has no Worker and (sometimes) no URL.createObjectURL; DFE's linter spins up a Blob-URL
    // worker. Stub them so the editor still BUILDS (lint simply never responds — the exact graceful
    // degradation the shipping CSP forces, D-02). The CSP refusal itself is asserted in Playwright.
    const g = globalThis as unknown as { Worker?: unknown; URL: typeof URL };
    if (typeof g.Worker === "undefined") {
      g.Worker = class {
        onmessage: unknown = null;
        onerror: unknown = null;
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

  async function activateDfe() {
    installMockIpc();
    const brokers = installPluginBrokerMocks({ vault: brokerVault({ "data.json": "{}\n" }), initialData: {} });

    // A model Vault with one file per DFE-handled extension so openFile routes through its view.
    const backend = new FakeBackend({
      "data.json": '{\n  "a": 1\n}\n',
      "notes.yaml": "a: 1\n",
      "doc.xml": "<r/>\n",
      "plain.txt": "hello\n",
    });
    const vault = new Vault(backend);
    await vault.load();
    const buffers = new BufferStore(vault, () => []);
    const ws = new Workspace(vault, buffers);

    const manifest = {
      id: DFE_ID,
      name: String(fixture.manifest?.name ?? "Data Files Editor"),
      version: String(fixture.manifest?.version ?? "1.4.0"),
      minAppVersion: String(fixture.manifest?.minAppVersion ?? "0.15.0"),
      author: String(fixture.manifest?.author ?? "ZukTol"),
      description: String(fixture.manifest?.description ?? ""),
    } as PluginManifest;

    defineRealFactory(DFE_ID, fixture.mainBytes!);
    const activation = await buildActivation({
      id: DFE_ID,
      manifest,
      ws,
      vault,
      metadataCache: {} as MetadataCache,
      token: brokers.token,
      basePath: brokers.basePath,
    });
    // DFE's onload does `this.loadSettings().then(() => { register… })` WITHOUT awaiting it, so
    // registerView/registerExtensions/addSettingTab land AFTER onload resolves (once loadData's
    // plugin_data round-trip settles). Flush the microtask+IPC chain before exposing the activation.
    await flush();
    return { ...activation, ws, vault, backend, brokers };
  }

  it("re-hashes to the pinned D-12 sha256 (the only artifact that loads)", () => {
    expect(fixture.sha256).toBe(curatedById(DFE_ID)?.sha256);
  });

  it("loads and completes onload() (status loaded, no rethrow)", async () => {
    const { result } = await activateDfe();
    expect(result.status).toBe("loaded");
    expect(result.error).toBeUndefined();
    expect(result.plugin).toBeDefined();
  });

  it("registers its view + json/yaml/xml/txt extensions; a .json opens in ITS TextFileView", async () => {
    const { ws } = await activateDfe();
    for (const path of ["data.json", "notes.yaml", "doc.xml", "plain.txt"]) {
      const file = ws.vault.getFileByPath(path)!;
      const leaf = await ws.openFile(file);
      await flush();
      // Not the fallback Unsupported view: it is the plugin's OWN TextFileView subclass instance.
      expect(leaf.view).toBeInstanceOf(TextFileView);
      expect((leaf.view as TextFileView).getViewType()).toBeTruthy();
    }
  });

  it("the opened .json view produced its editing DOM and round-tripped the file bytes", async () => {
    const { ws } = await activateDfe();
    const file = ws.vault.getFileByPath("data.json")!;
    const leaf = await ws.openFile(file);
    await flush();
    const view = leaf.view as TextFileView & { containerEl: HTMLElement };
    // onLoadFile read the file through app.vault (sha/WriteLog model) into the view.
    expect(view.file?.path).toBe("data.json");
    expect(view.data).toContain('"a"');
    // The view built an editing surface (a CodeMirror editor) into its container.
    expect(view.containerEl).toBeTruthy();
    expect(view.containerEl.querySelector(".cm-editor")).not.toBeNull();
  });

  it("renders its Setting tab with controls", async () => {
    const { settingTabs } = await activateDfe();
    expect(settingTabs.length).toBeGreaterThanOrEqual(1);
    const tab = settingTabs[0]! as unknown as { display(): void; containerEl: HTMLElement };
    tab.display();
    // A PluginSettingTab.display() that built Setting rows leaves children in its containerEl.
    expect(tab.containerEl.childElementCount).toBeGreaterThan(0);
  });

  it("vault.create + adapter.exists work via the broker (the DFE data-file grant surface)", async () => {
    const { app, brokers } = await activateDfe();
    const vaultApi = (app as App).vault as unknown as {
      create(path: string, data: string): Promise<{ path: string }>;
      adapter: { exists(path: string): Promise<boolean> };
    };
    const created = await vaultApi.create("new-data.json", "{}\n");
    expect(created.path).toBe("new-data.json");

    const exists = await vaultApi.adapter.exists("data.json");
    expect(exists).toBe(true);
    // adapter.exists reached the plugin_fs broker (D-07), token-authenticated (D-05).
    expect(brokers.record.fs.some((op) => op.op === "exists" && op.path === "data.json")).toBe(true);
  });
});
