// Test-only entry for harness.html: installs the mocked ipc, seeds an in-memory vault, mounts the app.
import { EditorView } from "@codemirror/view";
import type { PluginManifest } from "obsidian";
import { services } from "../app/services";
import { installMockIpc, emitEvent } from "./mock-ipc";
import { memoryVault } from "./mocks/vault-basic";
import "./mocks/vault-ops";
import "./mocks/index-mock";
import "./mocks/search";
import "./mocks/bookmarks";
import "./mocks/external";
import { brainMock, seedBrains, setWriteOnline, type BrainSeed } from "./mocks/brain";
// Register the sync_*/auth_* surface (03-04); 03-17 fills the mock behaviors so the sync/auth UI is
// driveable under Playwright. The side-effect of importing registers every command.
import { armSyncConflict } from "./mocks/sync";
import "./mocks/auth";
import { setReopenable } from "./mocks/vault-state";
import { setMockNow } from "./mocks/history";

interface SeedFile {
  path: string;
  text: string;
}

declare global {
  interface Window {
    __SEED__?: SeedFile[];
    /** Makes vault_reopen_last return this path (simulates a previously opened vault). */
    __REOPEN__?: string;
    /** Pre-populates the brain mock (Phase 4 panels). */
    __BRAINS__?: BrainSeed[];
    /** Test-only (03-17 Playwright): arm the next sync pass to surface one conflict row. */
    __syncTest: { armConflict(): void };
    /** Test-only: flips a brain's write path (by name) so queued writes stay pending or get delivered. */
    __brainTest: { setWriteOnline(brainName: string, online: boolean): void };
    __memvault: {
      text(p: string): string;
      writeCount(): number;
      paths(): string[];
      emit(name: string, payload?: unknown): Promise<void>;
      setNow(ms: number | null): void;
      /** Test-only: rewrites backend text (simulates the agent editing a file) without emitting an event. */
      seed(path: string, text: string): void;
    };
    /** Test-only editor introspection (fidelity matrix). Installed here, never by the production entry. */
    __cm: {
      state(): { doc: string; from: number; to: number };
      setSelection(anchor: number, head?: number): void;
      /** Replaces the whole document (used to restore a row's doc between editing steps). */
      setDoc(text: string): void;
      /** Text of every rendered .cm-line joined with LF (hidden markers are absent). */
      visibleText(): string;
      /** Source line number (1-based) and text of a rendered .cm-line element, by its DOM index. */
      lineAt(domIndex: number): { number: number; text: string };
    };
    /**
     * Test-only (05-14 Playwright): activate a curated plugin in the live app. Populates the shim
     * registry, wires a WorkspaceFacade over the REAL app Workspace, loads the plugin factory from a
     * same-origin `/__plugin/<id>/main.js` script (CSP `script-src 'self'` — mirrors lattice-plugin://),
     * then opens `path` so the plugin's view renders in the main pane. Only defined here, only called
     * by e2e/plugins-real.spec.ts, so other specs are unaffected (heavy imports are lazy).
     */
    __activatePlugin: (opts: { id: string; path: string; manifest: PluginManifest; git?: boolean; freshInstall?: boolean }) => Promise<{ status: string; viewTypes: string[] }>;
    /**
     * Test-only (05-16 Playwright): a REAL git runner, exposed by the git spec via
     * `page.exposeFunction`. The harness's plugin_exec mock delegates obsidian-git's spawns to it so
     * the UNMODIFIED bundle drives the system git under the real WebKit engine. Absent for all other specs.
     */
    __gitExec?: (program: string, args: string[]) => Promise<{ code: number | null; stdout: string; stderr: string }>;
    /** Test-only (05-16): the activated obsidian-git plugin instance, for driving gitManager.status/commit. */
    __gitPlugin?: unknown;
    /**
     * Test-only (05-15 Playwright): open a registered plugin ItemView by its (minified) view type in
     * the main pane, so project-manager's table/view renders under the real engine. The type strings
     * come from the `viewTypes` returned by `__activatePlugin`.
     */
    __openView?: (type: string) => Promise<void>;
    /**
     * Test-only (05-17 Playwright): the setting tabs the activated plugin added, so the icon-folder
     * spec can render one via `display()` under the real WebKit engine. Absent for specs that do not
     * activate a plugin. Populated by `__activatePlugin`.
     */
    __pluginSettingTabs?: Array<{ display(): void; containerEl: HTMLElement }>;
    /** Test-only (05-17): the activated plugin instance, for driving plugin-specific surfaces. */
    __activePlugin?: unknown;
  }
}

installMockIpc();
for (const f of window.__SEED__ ?? []) memoryVault.seed(f.path, f.text);

if (window.__BRAINS__) seedBrains(window.__BRAINS__);

if (window.__REOPEN__) setReopenable(window.__REOPEN__);

window.__syncTest = { armConflict: () => armSyncConflict() };

window.__brainTest = {
  setWriteOnline: (brainName, online) => {
    const b = brainMock.brains.find((x) => x.name === brainName);
    if (b) setWriteOnline(b.id, online);
  },
};

window.__memvault = {
  text: (p) => memoryVault.text(p),
  writeCount: () => memoryVault.writeCount,
  paths: () => memoryVault.paths(),
  emit: (name, payload) => emitEvent(name, payload),
  setNow: (ms) => setMockNow(ms),
  seed: (path, text) => memoryVault.seed(path, text),
};

const mainView = (): EditorView => {
  const dom = document.querySelector<HTMLElement>(".cm-editor");
  const view = dom ? EditorView.findFromDOM(dom) : null;
  if (!view) throw new Error("no editor mounted");
  return view;
};
window.__cm = {
  state: () => {
    const v = mainView();
    const r = v.state.selection.main;
    return { doc: v.state.doc.toString(), from: r.from, to: r.to };
  },
  setSelection: (anchor, head) => mainView().dispatch({ selection: { anchor, head: head ?? anchor } }),
  setDoc: (text) => {
    const v = mainView();
    v.dispatch({ changes: { from: 0, to: v.state.doc.length, insert: text }, selection: { anchor: 0 } });
  },
  visibleText: () => Array.from(mainView().contentDOM.querySelectorAll(".cm-line"), (l) => l.textContent ?? "").join("\n"),
  lineAt: (domIndex) => {
    const v = mainView();
    const el = v.contentDOM.querySelectorAll(".cm-line")[domIndex];
    const line = v.state.doc.lineAt(v.posAtDOM(el, 0));
    return { number: line.number, text: line.text };
  },
};

window.__activatePlugin = async ({ id, path, manifest, git, freshInstall }) => {
  // Lazy imports: the shim bootstrap (installGlobals + stylesheets + registry) and the broker mocks
  // only load when a plugin is actually activated, so the other e2e specs pay nothing.
  const [{ buildActivation }, { installPluginBrokerMocks }, { installDefine }] = await Promise.all([
    import("../plugin-host/bootstrap"),
    import("./plugin-broker-mock"),
    import("../plugin-host/loader/define"),
  ]);
  const svc = services();
  // Capture the (minified) view types the plugin registers so the spec can open an ItemView by type.
  const viewTypes: string[] = [];
  const origRegisterView = svc.workspace.registerViewFactory.bind(svc.workspace);
  svc.workspace.registerViewFactory = (type, factory) => {
    viewTypes.push(type);
    return origRegisterView(type, factory);
  };
  const brokers = installPluginBrokerMocks({
    vault: {
      has: (p) => memoryVault.paths().includes(p),
      read: (p) => memoryVault.text(p),
      put: (p, c) => memoryVault.seed(p, c),
      remove: () => {},
      rename: () => {},
    },
    basePath: "/mock/vault",
    // A fresh install has no data.json, so loadData() must return null (not {}): icon-folder (05-17)
    // starts from DEFAULT_SETTINGS then migrates + saves back. Other plugins keep the `{}` default.
    initialData: freshInstall ? undefined : {},
  });

  // Load the plugin factory as a SAME-ORIGIN script (served by Playwright's route at
  // /__plugin/<id>/main.js, wrapping the pinned bytes in __latticeDefine). script-src 'self' allows
  // it — the faithful stand-in for the Rust lattice-plugin:// scheme (D-02).
  installDefine();
  await new Promise<void>((resolve, reject) => {
    const s = document.createElement("script");
    s.src = `/__plugin/${id}/main.js`;
    s.onload = () => resolve();
    s.onerror = () => reject(new Error(`failed to load /__plugin/${id}/main.js`));
    document.head.appendChild(s);
  });

  // obsidian-git (05-16): wire the brokered Node builtins + a plugin_exec bridge to REAL git so the
  // unmodified bundle runs under WebKit. plugin_exec delegates each git spawn to `window.__gitExec`
  // (a real git runner the spec exposes), streaming its output line-by-line like the Rust broker.
  let nodePolyfills: Parameters<typeof buildActivation>[0]["nodePolyfills"];
  if (git) {
    const [{ makePreflight }, { registerMockCommand, sendChannelMessage, endChannel }] = await Promise.all([
      import("../plugin-host/node-polyfills/index"),
      import("./mock-ipc"),
    ]);
    nodePolyfills = {
      token: brokers.token,
      basePath: brokers.basePath,
      grants: { allow: ["fs.vault", "fs.adapter", "exec.git"], deny: [] },
      preflight: makePreflight({
        [brokers.basePath]: { isFile: false, isDirectory: true, size: 0, mtimeMs: 1 },
        [`${brokers.basePath}/.git`]: { isFile: false, isDirectory: true, size: 0, mtimeMs: 1 },
      }),
      platform: "darwin",
    };
    let n = 0;
    registerMockCommand("plugin_exec", async (args) => {
      const op = args.op as { op: string; program?: string; args: string[]; child?: number };
      const channel = args.onEvent;
      if (op.op === "kill") return op.child ?? 0;
      const id = ++n;
      const res = (await window.__gitExec?.(op.program ?? "git", op.args)) ?? { code: 1, stdout: "", stderr: "git bridge missing" };
      for (const line of res.stdout.split("\n")) if (line.length > 0) sendChannelMessage(channel, { kind: "stdout", child: id, line });
      for (const line of res.stderr.split("\n")) if (line.length > 0) sendChannelMessage(channel, { kind: "stderr", child: id, line });
      sendChannelMessage(channel, { kind: "exit", child: id, code: res.code });
      endChannel(channel);
      return id;
    });
  }

  const activation = await buildActivation({
    id,
    manifest,
    ws: svc.workspace,
    vault: svc.vault,
    metadataCache: svc.metadataCache,
    token: brokers.token,
    basePath: brokers.basePath,
    nodePolyfills,
  });
  if (git) window.__gitPlugin = activation.result.plugin;
  // Expose the plugin + its setting tabs so a spec can render a setting tab under the real engine
  // (05-17 icon-folder). Generic: every activated plugin gets these; specs read what they need.
  window.__activePlugin = activation.result.plugin;
  window.__pluginSettingTabs = activation.settingTabs as unknown as Array<{ display(): void; containerEl: HTMLElement }>;
  svc.workspace.setLayoutReady();
  await new Promise((r) => setTimeout(r, 60));
  const file = svc.vault.getFileByPath(path);
  if (file) await svc.workspace.openFile(file);
  await new Promise((r) => setTimeout(r, 60));

  // Expose an "open a registered ItemView by type" hook for the PM view-render assertion.
  window.__openView = async (type: string) => {
    // Reuse the active (empty) main-pane leaf so the hosted view becomes the SHOWN pane, not a
    // background tab, then make it active so the Svelte chrome reveals the plugin-view-host.
    const leaf = svc.workspace.getLeaf(false);
    await svc.workspace.applyViewState(leaf, { type, active: true });
    svc.workspace.setActiveLeaf(leaf);
    await new Promise((r) => setTimeout(r, 80));
  };

  return { status: activation.result.status, viewTypes };
};

await import("../main");
