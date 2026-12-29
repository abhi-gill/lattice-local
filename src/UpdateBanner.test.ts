import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { mount, unmount, flushSync, tick } from "svelte";

type ProgressCb = (p: { chunk: number; total: number | null }) => void;
type StateCb = (s: { state: string }) => void;

const h = vi.hoisted(() => ({
  checkForUpdate: vi.fn(),
  applyUpdate: vi.fn(),
  onUpdateProgress: vi.fn(),
  onUpdateState: vi.fn(),
  appInfo: vi.fn(),
  openVaultDialog: vi.fn(),
  reopenLastVault: vi.fn(),
  vaultInfo: vi.fn(),
  getAppState: vi.fn(),
  setAppState: vi.fn(),
}));
vi.mock("./ipc", () => h);
// App mounts the Brains view, whose subscriptions (src/ipc/brain.ts) call the Tauri event API's `listen`. Outside a Tauri
// webview that throws inside a promise nobody awaits (7 unhandled rejections). Give it a working `listen` that never fires;
// real errors still fail the run (no global unhandledRejection handler, no dangerouslyIgnoreUnhandledErrors).
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async () => () => {}),
  emit: vi.fn(async () => {}),
}));

import App from "./App.svelte";

let progressCb: ProgressCb | undefined;
let stateCb: StateCb | undefined;
const unlistenProgress = vi.fn();
const unlistenState = vi.fn();
let app: ReturnType<typeof mount> | undefined;

async function settle() {
  for (let i = 0; i < 5; i++) await tick();
  flushSync();
}

const q = (id: string) => document.querySelector(`[data-testid="${id}"]`) as HTMLElement | null;

beforeEach(() => {
  document.body.replaceChildren();
  Object.values(h).forEach((f) => f.mockReset());
  unlistenProgress.mockReset();
  unlistenState.mockReset();
  progressCb = undefined;
  stateCb = undefined;
  h.appInfo.mockResolvedValue({ name: "Lattice", version: "0.1.0", identifier: "x" });
  h.onUpdateProgress.mockImplementation(async (cb: ProgressCb) => {
    progressCb = cb;
    return unlistenProgress;
  });
  h.onUpdateState.mockImplementation(async (cb: StateCb) => {
    stateCb = cb;
    return unlistenState;
  });
});

afterEach(() => {
  if (app) unmount(app);
  app = undefined;
});

async function mountApp() {
  app = mount(App, { target: document.body });
  await settle();
}

describe("update banner wiring", () => {
  it("renders no banner when there is no update", async () => {
    h.checkForUpdate.mockResolvedValue(null);
    await mountApp();
    expect(q("update-banner")).toBeNull();
  });

  it("checks once on mount and renders the banner with the version", async () => {
    h.checkForUpdate.mockResolvedValue({ version: "0.1.1", notes: null });
    await mountApp();
    expect(h.checkForUpdate).toHaveBeenCalledTimes(1);
    expect(q("update-banner")?.textContent).toContain("0.1.1");
  });

  it("clicking update calls applyUpdate once and disables the button", async () => {
    h.checkForUpdate.mockResolvedValue({ version: "0.1.1", notes: "n" });
    h.applyUpdate.mockReturnValue(new Promise(() => {}));
    await mountApp();
    q("update-apply")!.click();
    await settle();
    expect(h.applyUpdate).toHaveBeenCalledTimes(1);
    expect(h.applyUpdate).toHaveBeenCalledWith();
    expect((q("update-apply") as HTMLButtonElement).disabled).toBe(true);
  });

  it("shows progress percent and state from subscriptions", async () => {
    h.checkForUpdate.mockResolvedValue({ version: "0.1.1", notes: null });
    await mountApp();
    expect(h.onUpdateProgress).toHaveBeenCalledTimes(1);
    expect(h.onUpdateState).toHaveBeenCalledTimes(1);
    progressCb!({ chunk: 50, total: 100 });
    stateCb!({ state: "installing" });
    await settle();
    const text = q("update-banner")!.textContent!;
    expect(text).toContain("50%");
    expect(text).toContain("installing");
  });

  it("shows apply errors; a failed startup check is silent", async () => {
    h.checkForUpdate.mockResolvedValue({ version: "0.1.1", notes: null });
    h.applyUpdate.mockRejectedValue("update: cannot replace the app in its current location");
    await mountApp();
    q("update-apply")!.click();
    await settle();
    expect(q("update-banner")!.textContent).toContain("cannot replace the app");
    expect((q("update-apply") as HTMLButtonElement).disabled).toBe(false);

    unmount(app!);
    document.body.replaceChildren();
    h.checkForUpdate.mockRejectedValue("offline");
    await mountApp();
    expect(q("update-banner")).toBeNull();
    expect(document.body.textContent).toContain("Lattice");
  });

  it("unlistens on destroy", async () => {
    h.checkForUpdate.mockResolvedValue({ version: "0.1.1", notes: null });
    await mountApp();
    unmount(app!);
    app = undefined;
    await settle();
    expect(unlistenProgress).toHaveBeenCalledTimes(1);
    expect(unlistenState).toHaveBeenCalledTimes(1);
  });
});
