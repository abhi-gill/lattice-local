// What the Notifications panel really sends to Rust: every command name goes through the real ipc modules with only the
// bottom `invoke` mocked, so a panel that called a removed or unknown command would fail here. Also guards that the old
// single-topic alert surface stays deleted.
import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { mount, unmount, flushSync, tick } from "svelte";

const calls = vi.hoisted(() => ({ names: [] as string[] }));
vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async (cmd: string) => {
    calls.names.push(cmd);
    const channels = ["attention", "review", "status", "infra"].map((id) => ({
      id,
      enabled: true,
      topic: `lattice-${id}`,
      defaultTopic: `lattice-${id}`,
      defaultPriority: 2,
    }));
    const view = { server: "https://ntfy.example.org", allowPrivateNetwork: false, credentialHost: "ntfy.example.org", credentialSet: true, active: true, channels };
    const status = { supported: true, configPath: "/Users/test/.config/ntfy-macos/config.yml", configExists: true, backupExists: false, appInstalled: true, running: true, credentialPresent: true };
    switch (cmd) {
      case "notifications_get":
      case "notifications_server_set":
      case "notifications_channel_set":
        return view;
      case "notifications_test":
        return { ok: true, message: "Test sent" };
      case "notifications_simulate_blocked":
        return [
          { channel: "attention", ok: true, message: "sent" },
          { channel: "status", ok: true, message: "sent" },
        ];
      case "notifier_status":
        return status;
      case "notifier_config_write":
        return { configPath: status.configPath, backedUp: false, status };
      case "secret_set":
      case "secret_delete":
        return undefined;
      default:
        throw new Error(`unexpected command ${cmd}`);
    }
  }),
}));

import Notifications from "./Notifications.svelte";

const NOTIF_COMMANDS = [
  "notifications_get",
  "notifications_server_set",
  "notifications_channel_set",
  "notifications_test",
  "notifications_simulate_blocked",
  "notifier_status",
  "notifier_config_write",
];

let app: ReturnType<typeof mount> | undefined;
async function settle() {
  for (let i = 0; i < 6; i++) {
    await new Promise((r) => setTimeout(r, 0));
    await tick();
  }
  flushSync();
}
const click = async (id: string) => {
  document.querySelector<HTMLElement>(`[data-testid="${id}"]`)!.click();
  await settle();
};

beforeEach(() => {
  calls.names.length = 0;
});
afterEach(() => {
  if (app) unmount(app);
  app = undefined;
  document.body.replaceChildren();
});

describe("Notifications ipc surface", () => {
  it("sends only notifications_*, notifier_* and the keychain secret commands, and every notification command is used", async () => {
    app = mount(Notifications, { target: document.body, props: {} });
    await settle();
    await click("alert-save");
    await click("notif-channel-attention-save");
    await click("notif-channel-review-test");
    await click("notif-simulate");
    await click("notif-write-notifier");
    await click("alert-cred-clear");
    const input = document.querySelector<HTMLInputElement>('[data-testid="alert-cred-input"]')!;
    input.value = ["fixture", "credential", "value"].join("-");
    input.dispatchEvent(new Event("input", { bubbles: true }));
    await settle();
    await click("alert-cred-set");

    const names = new Set(calls.names);
    for (const n of names) expect(n).toMatch(/^(notifications_|notifier_|secret_(set|delete)$)/);
    for (const n of NOTIF_COMMANDS) expect(names.has(n)).toBe(true);
    expect(calls.names.some((n) => n.includes("fleet_alerts"))).toBe(false);
  });
});

// Every source file under src/ as text (Vite's glob, so no Node typings are needed).
const sources = import.meta.glob("../../**/*.{ts,svelte}", { query: "?raw", import: "default", eager: true }) as Record<string, string>;

describe("the removed single-topic alert surface stays removed", () => {
  it("has no src/ipc/fleet-alerts module", () => {
    expect(Object.keys(sources).some((p) => p.endsWith("/ipc/fleet-alerts.ts"))).toBe(false);
  });

  it("is named by no source file (the old command prefix appears only in this guard)", () => {
    const prefix = ["fleet", "alerts", ""].join("_");
    const hits = Object.entries(sources)
      .filter(([p]) => !p.endsWith("Notifications.ipc.test.ts"))
      .filter(([, text]) => text.includes(prefix))
      .map(([p]) => p);
    expect(hits).toEqual([]);
  });

  it("the glob really sees the panel (the check above can fail)", () => {
    expect(Object.keys(sources).some((p) => p.endsWith("Notifications.svelte"))).toBe(true);
  });
});
