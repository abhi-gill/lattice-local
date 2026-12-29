import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { flushSync, mount, tick, unmount } from "svelte";
import { installMockIpc } from "../../testing/mock-ipc";
import { armSyncConflict, resetSyncMock, seedSyncProvider, syncMock } from "../../testing/mocks/sync";
import { uiBus } from "../../app/ui-bus";
import { __resetSyncStore, getSyncStore } from "./sync-store";
import ProviderSettings from "./ProviderSettings.svelte";

beforeAll(() => installMockIpc());
let app: ReturnType<typeof mount> | undefined;
beforeEach(() => {
  resetSyncMock();
  __resetSyncStore();
});
afterEach(() => {
  if (app) unmount(app);
  app = undefined;
  document.body.replaceChildren();
  vi.restoreAllMocks();
});

const settle = async () => {
  for (let i = 0; i < 10; i++) {
    await new Promise((r) => setTimeout(r, 0));
    await tick();
  }
  flushSync();
};
const q = (id: string) => document.querySelector<HTMLElement>(`[data-testid="${id}"]`);
const all = (id: string) => [...document.querySelectorAll<HTMLElement>(`[data-testid="${id}"]`)];
const type = (id: string, v: string) => {
  const el = q(id) as HTMLInputElement;
  el.value = v;
  el.dispatchEvent(new Event("input", { bubbles: true }));
};
const choose = (id: string, v: string) => {
  const el = q(id) as HTMLSelectElement;
  el.value = v;
  el.dispatchEvent(new Event("change", { bubbles: true }));
};
const click = async (id: string) => {
  q(id)!.click();
  await settle();
};

async function openSyncSettings() {
  app = mount(ProviderSettings, { target: document.body });
  await settle();
  uiBus.trigger("openSyncSettings");
  await settle();
}

const callNames = () => syncMock.calls.map((c) => c.name);

describe("Sync settings UI", () => {
  it("opens on openSyncSettings and loads over the sync_* wrappers", async () => {
    await openSyncSettings();
    expect(q("sync-settings")).not.toBeNull();
    expect(callNames()).toContain("sync_status");
    expect(callNames()).toContain("sync_provider_list");
    expect(callNames()).toContain("sync_conflicts_list");
    expect(callNames()).toContain("sync_e2e_status");
  });

  it("renders the D-11 git-plaintext and D-12 metadata-leak notices", async () => {
    await openSyncSettings();
    const git = q("notice-git-plaintext");
    const meta = q("notice-metadata-leak");
    expect(git?.textContent?.toLowerCase()).toContain("plaintext");
    expect(git?.textContent).toContain("D-11");
    expect(meta?.textContent?.toLowerCase()).toContain("file count");
    expect(meta?.textContent).toContain("D-12");
  });

  it("adds a provider with a user-entered endpoint (D-15, nothing hardcoded)", async () => {
    await openSyncSettings();
    expect(q("providers-empty")).not.toBeNull();
    type("provider-input-name", "My server");
    choose("provider-input-kind", "custom");
    type("provider-input-endpoint", "https://sync.example.test");
    await settle();
    await click("provider-save");
    expect(callNames()).toContain("sync_provider_set");
    expect(q("provider-name")?.textContent).toBe("My server");
    expect(q("provider-endpoint")?.textContent).toBe("https://sync.example.test");
  });

  it("enabling E2E shows the recovery kit ONCE and never persists it on the store", async () => {
    await openSyncSettings();
    await click("e2e-enable");
    // Shown once with the explicit warning.
    expect(q("recovery-kit-shown")).not.toBeNull();
    expect(q("recovery-kit-warning")?.textContent?.toLowerCase()).toContain("shown only once");
    expect((q("recovery-kit-header") as HTMLTextAreaElement).value).toContain("passphrase");
    expect((q("recovery-kit-blob") as HTMLTextAreaElement).value.length).toBeGreaterThan(0);

    // The store must NOT retain the kit (threat T-03-17-2).
    const store = getSyncStore() as unknown as Record<string, unknown>;
    expect("recoveryKit" in store).toBe(false);
    expect("kit" in store).toBe(false);
    for (const v of Object.values(store)) {
      if (typeof v === "string") expect(v).not.toContain("recall-ember");
    }

    // Acknowledge -> the kit is dropped and cannot be shown again.
    await click("recovery-kit-ack");
    expect(q("recovery-kit-shown")).toBeNull();
  });

  it("a sync run that hits a conflict adds a conflict row (sync:conflict event)", async () => {
    await openSyncSettings();
    expect(q("conflict-empty")).not.toBeNull();
    armSyncConflict();
    await click("sync-run");
    expect(callNames()).toContain("sync_now");
    expect(all("conflict-item").length).toBe(1);
    expect(q("conflict-path")?.textContent).toContain("conflict");
  });

  it("recovery entry calls sync_recover with the kit + passphrase redacted on receipt", async () => {
    // A fresh device: not yet enabled. Seed a provider so the panel is realistic.
    seedSyncProvider({ name: "Server", kind: "custom", endpoint: "https://s.test" });
    await openSyncSettings();
    await click("recovery-open");
    type("recovery-input-kit", "KIT-BLOB-BASE64==");
    type("recovery-input-passphrase", "recall-ember-0-lattice-7f3a92");
    await settle();
    await click("recovery-submit");
    const recover = syncMock.calls.find((c) => c.name === "sync_recover");
    expect(recover).toBeDefined();
    // The kit + passphrase are redacted the moment the call is recorded (never retained in the mock).
    expect(recover?.args.kit).toBe("<dropped>");
    expect(recover?.args.passphrase).toBe("<dropped>");
    expect(q("recovery-done")).not.toBeNull();
  });
});
