// Notifications panel: server, write-only credential, one row per channel (enabled, topic, test) and the Mac notifier.
// The ipc modules are mocked, so the test controls what Rust answers. Which commands the panel really sends, and that
// the removed single-topic alert surface is gone, is checked in Notifications.ipc.test.ts.
import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { mount, unmount, flushSync, tick } from "svelte";
import type { ChannelId, NotificationsView, NotifierStatus } from "../../ipc/notifications";

const h = vi.hoisted(() => ({
  notificationsGet: vi.fn(),
  notificationsServerSet: vi.fn(),
  notificationsChannelSet: vi.fn(),
  notificationsTest: vi.fn(),
  notificationsSimulateBlocked: vi.fn(),
  notifierStatus: vi.fn(),
  notifierConfigWrite: vi.fn(),
  setSecret: vi.fn(),
  deleteSecret: vi.fn(),
  secretExists: vi.fn(),
}));
vi.mock("../../ipc/notifications", async (orig) => ({
  ...(await orig<typeof import("../../ipc/notifications")>()),
  notificationsGet: h.notificationsGet,
  notificationsServerSet: h.notificationsServerSet,
  notificationsChannelSet: h.notificationsChannelSet,
  notificationsTest: h.notificationsTest,
  notificationsSimulateBlocked: h.notificationsSimulateBlocked,
  notifierStatus: h.notifierStatus,
  notifierConfigWrite: h.notifierConfigWrite,
}));
vi.mock("../../ipc/secrets", () => ({
  setSecret: h.setSecret,
  deleteSecret: h.deleteSecret,
  secretExists: h.secretExists,
}));

import Notifications from "./Notifications.svelte";

let app: ReturnType<typeof mount> | undefined;

async function settle() {
  for (let i = 0; i < 6; i++) {
    await new Promise((r) => setTimeout(r, 0));
    await tick();
  }
  flushSync();
}
const q = (id: string) => document.querySelector<HTMLElement>(`[data-testid="${id}"]`);
const input = (id: string) => q(id) as HTMLInputElement;
const button = (id: string) => q(id) as HTMLButtonElement;
/** Everything a user or a script could read off the page: text, every attribute value, every input's value. */
const everything = (): string[] => {
  const out: string[] = [document.body.textContent ?? ""];
  for (const el of document.querySelectorAll("*")) {
    for (const a of Array.from(el.attributes)) out.push(a.value);
    if (el instanceof HTMLInputElement) out.push(el.value);
  }
  return out;
};
const click = async (id: string) => {
  q(id)!.click();
  await settle();
};
const type = async (id: string, value: string) => {
  const el = input(id);
  el.value = value;
  el.dispatchEvent(new Event("input", { bubbles: true }));
  await settle();
};
const check = async (id: string, on: boolean) => {
  const el = input(id);
  el.checked = on;
  el.dispatchEvent(new Event("change", { bubbles: true }));
  await settle();
};

const IDS: ChannelId[] = ["attention", "review", "status", "infra"];
const PRIORITY: Record<ChannelId, number> = { attention: 4, review: 3, status: 2, infra: 2 };
const channels = (over: Partial<Record<ChannelId, { enabled?: boolean; topic?: string }>> = {}) =>
  IDS.map((id) => ({
    id,
    enabled: false,
    topic: `lattice-${id}`,
    defaultTopic: `lattice-${id}`,
    defaultPriority: PRIORITY[id],
    ...(over[id] ?? {}),
  }));

const BLANK: NotificationsView = {
  server: "",
  allowPrivateNetwork: false,
  credentialHost: null,
  credentialSet: false,
  active: false,
  channels: channels(),
};
const SAVED: NotificationsView = {
  server: "https://ntfy.example.org",
  allowPrivateNetwork: false,
  credentialHost: "ntfy.example.org",
  credentialSet: false,
  active: true,
  channels: channels({ attention: { enabled: true } }),
};
const MAC: NotifierStatus = {
  supported: true,
  configPath: "/Users/test/.config/ntfy-macos/config.yml",
  configExists: false,
  backupExists: false,
  appInstalled: true,
  running: true,
  credentialPresent: true,
};
const NOT_MAC: NotifierStatus = {
  supported: false,
  configPath: "",
  configExists: false,
  backupExists: false,
  appInstalled: false,
  running: false,
  credentialPresent: null,
};

async function open(view: NotificationsView = BLANK, status: NotifierStatus = NOT_MAC) {
  h.notificationsGet.mockResolvedValue(structuredClone(view));
  h.notifierStatus.mockResolvedValue({ ...status });
  app = mount(Notifications, { target: document.body, props: {} });
  await settle();
}

beforeEach(() => {
  for (const f of Object.values(h)) f.mockReset();
});
afterEach(() => {
  if (app) unmount(app);
  app = undefined;
  document.body.replaceChildren();
});

describe("notifications panel", () => {
  it("loads the saved server and one row per channel, in order, with topic, enabled state and default priority", async () => {
    await open(SAVED);
    expect(input("alert-server").value).toBe("https://ntfy.example.org");
    expect(q("alert-active")!.textContent).toBe("sending");
    const rows = Array.from(document.querySelectorAll('[data-testid^="notif-channel-"][data-testid$="-topic"]'));
    expect(rows.map((r) => (r as HTMLInputElement).value)).toEqual(["lattice-attention", "lattice-review", "lattice-status", "lattice-infra"]);
    expect(input("notif-channel-attention-enabled").checked).toBe(true);
    expect(input("notif-channel-review-enabled").checked).toBe(false);
    expect(q("notif-channel-infra")!.textContent).toContain("default priority 2 (4 on failure)");
    expect(q("notif-channel-status")!.textContent).not.toContain("on failure");
    expect(q("notif-channel-attention")!.textContent).toContain("default priority 4");
    expect(q("alert-cred-state")!.textContent).toBe("not set");
  });

  it("warns that a topic is the only protection on a public server", async () => {
    await open();
    expect(document.body.textContent).toContain("a topic is the only");
    expect(document.body.textContent).toContain("hard-to-guess topic names");
  });

  it("a failed read of the settings says so instead of showing empty fields", async () => {
    h.notificationsGet.mockRejectedValue("keychain: unavailable");
    app = mount(Notifications, { target: document.body, props: {} });
    await settle();
    expect(q("alert-load-error")!.textContent).toContain("keychain: unavailable");
    expect(q("alert-server")).toBeNull();
    expect(q("notif-channel-attention")).toBeNull();
  });

  describe("the server", () => {
    it("saves what was typed, trimmed, and shows Saved", async () => {
      await open();
      h.notificationsServerSet.mockResolvedValue({ ...SAVED });
      await type("alert-server", " https://ntfy.example.org ");
      input("alert-private").click();
      await settle();
      await click("alert-save");
      expect(h.notificationsServerSet).toHaveBeenCalledWith({ server: "https://ntfy.example.org", allowPrivateNetwork: true });
      expect(q("alert-saved")).not.toBeNull();
      expect(q("alert-save-error")).toBeNull();
    });

    it("shows Rust's validation message inline and does not claim it saved", async () => {
      await open();
      h.notificationsServerSet.mockRejectedValue("invalid ntfy server: must start with https://");
      await type("alert-server", "http://ntfy.example.org");
      await click("alert-save");
      expect(q("alert-save-error")!.textContent).toBe("invalid ntfy server: must start with https://");
      expect(q("alert-saved")).toBeNull();
    });

    it("clears an earlier error after a successful save", async () => {
      await open();
      h.notificationsServerSet.mockRejectedValueOnce("invalid ntfy server");
      await click("alert-save");
      expect(q("alert-save-error")).not.toBeNull();
      h.notificationsServerSet.mockResolvedValueOnce({ ...SAVED });
      await click("alert-save");
      expect(q("alert-save-error")).toBeNull();
      expect(q("alert-saved")).not.toBeNull();
    });
  });

  describe("a channel row", () => {
    it("saves the enabled flag and the trimmed topic by id", async () => {
      await open(SAVED);
      h.notificationsChannelSet.mockImplementation((i: { id: ChannelId; enabled: boolean; topic: string }) =>
        Promise.resolve({ ...SAVED, channels: channels({ [i.id]: { enabled: i.enabled, topic: i.topic } }) }),
      );
      await check("notif-channel-review-enabled", true);
      await type("notif-channel-review-topic", " my-review-topic ");
      await click("notif-channel-review-save");
      expect(h.notificationsChannelSet).toHaveBeenCalledWith({ id: "review", enabled: true, topic: "my-review-topic" });
      expect(q("notif-channel-review-saved")).not.toBeNull();
      expect(input("notif-channel-review-topic").value).toBe("my-review-topic");
    });

    it("shows Rust's message for a bad topic in that row only, and does not claim it saved", async () => {
      await open(SAVED);
      h.notificationsChannelSet.mockRejectedValue("topic must be 1-64 characters of A-Z a-z 0-9 _ -");
      await type("notif-channel-status-topic", "bad topic");
      await click("notif-channel-status-save");
      expect(q("notif-channel-status-error")!.textContent).toBe("topic must be 1-64 characters of A-Z a-z 0-9 _ -");
      expect(q("notif-channel-status-saved")).toBeNull();
      expect(q("notif-channel-infra-error")).toBeNull();
      expect(input("notif-channel-status-topic").value).toBe("bad topic"); // the edit stays so it can be fixed
    });

    it("saving one row, or the server, keeps another row's unsaved edit", async () => {
      await open(SAVED);
      h.notificationsChannelSet.mockImplementation((i: { id: ChannelId; enabled: boolean; topic: string }) =>
        Promise.resolve({ ...SAVED, channels: channels({ [i.id]: { enabled: i.enabled, topic: i.topic } }) }),
      );
      await type("notif-channel-infra-topic", "unsaved-infra");
      await type("notif-channel-review-topic", "saved-review");
      await click("notif-channel-review-save");
      expect(input("notif-channel-infra-topic").value).toBe("unsaved-infra");
      h.notificationsServerSet.mockResolvedValue({ ...SAVED, channels: channels({ review: { topic: "saved-review" } }) });
      await click("alert-save");
      expect(input("notif-channel-infra-topic").value).toBe("unsaved-infra");
      expect(input("notif-channel-review-topic").value).toBe("saved-review");
    });

    it("an empty topic shows the default as its placeholder", async () => {
      await open(SAVED);
      expect(input("notif-channel-infra-topic").placeholder).toBe("lattice-infra");
    });
  });

  describe("send test", () => {
    it("sends the clicked channel's id and shows the result in that row only", async () => {
      await open(SAVED);
      h.notificationsTest.mockResolvedValue({ ok: true, message: "Test sent" });
      await click("notif-channel-review-test");
      expect(h.notificationsTest).toHaveBeenCalledWith("review");
      expect(q("notif-channel-review-test-result")!.textContent).toBe("Test sent");
      expect(q("notif-channel-review-test-result")!.className).toContain("al-ok");
      expect(q("notif-channel-attention-test-result")).toBeNull();
    });

    it("shows a failed send as a failure, not as success", async () => {
      await open(SAVED);
      h.notificationsTest.mockResolvedValue({ ok: false, message: "Not sent: HTTP 403" });
      await click("notif-channel-infra-test");
      expect(q("notif-channel-infra-test-result")!.textContent).toBe("Not sent: HTTP 403");
      expect(q("notif-channel-infra-test-result")!.className).toContain("al-err");
    });

    it("shows Rust's reason when nothing usable is saved", async () => {
      await open(SAVED);
      h.notificationsTest.mockRejectedValue("save a server first");
      await click("notif-channel-status-test");
      expect(q("notif-channel-status-test-result")!.textContent).toBe("save a server first");
    });

    it("is disabled for every channel until a valid server is saved", async () => {
      await open(BLANK);
      for (const id of IDS) expect(button(`notif-channel-${id}-test`).disabled).toBe(true);
    });
  });

  describe("the access credential", () => {
    it("is not offered until a valid server is saved", async () => {
      await open();
      expect(q("alert-cred-input")).toBeNull();
    });

    it("goes to the keychain under the server's host, then the field is empty and the value is nowhere in the page", async () => {
      await open(SAVED);
      h.setSecret.mockResolvedValue(undefined);
      const value = ["fixture", "credential", "value"].join("-"); // built at run time: no secret-like literal
      h.notificationsGet.mockResolvedValue({ ...SAVED, credentialSet: true });
      await type("alert-cred-input", value);
      expect(input("alert-cred-input").type).toBe("password");
      await click("alert-cred-set");
      expect(h.setSecret).toHaveBeenCalledWith("ntfy", "ntfy.example.org", value);
      expect(input("alert-cred-input").value).toBe("");
      expect(q("alert-cred-state")!.textContent).toBe("set");
      for (const seen of everything()) expect(seen).not.toContain(value);
    });

    it("is emptied from the field even when the keychain refuses it, and the error shows no value", async () => {
      await open(SAVED);
      const value = ["fixture", "credential", "value"].join("-");
      h.setSecret.mockRejectedValue("keychain: access denied");
      await type("alert-cred-input", value);
      await click("alert-cred-set");
      expect(input("alert-cred-input").value).toBe("");
      expect(q("alert-cred-msg")!.textContent).toBe("keychain: access denied");
      for (const seen of everything()) expect(seen).not.toContain(value);
    });

    it("cannot be set with an empty field", async () => {
      await open(SAVED);
      expect(button("alert-cred-set").disabled).toBe(true);
      expect(h.setSecret).not.toHaveBeenCalled();
    });

    it("is cleared with the write-only delete, and only when one is set", async () => {
      await open({ ...SAVED, credentialSet: true });
      expect(q("alert-cred-state")!.textContent).toBe("set");
      h.deleteSecret.mockResolvedValue(undefined);
      h.notificationsGet.mockResolvedValue({ ...SAVED, credentialSet: false });
      await click("alert-cred-clear");
      expect(h.deleteSecret).toHaveBeenCalledWith("ntfy", "ntfy.example.org");
      expect(q("alert-cred-state")!.textContent).toBe("not set");
      expect(button("alert-cred-clear").disabled).toBe(true);
    });

    it("a stored credential is reported as stored even when the refresh fails, with the refresh failure shown apart", async () => {
      await open(SAVED);
      h.setSecret.mockResolvedValue(undefined);
      h.notificationsGet.mockRejectedValue("settings unavailable");
      await type("alert-cred-input", ["fixture", "credential", "value"].join("-"));
      await click("alert-cred-set");
      expect(q("alert-cred-msg")!.textContent).toBe("Credential stored in the keychain.");
      expect(q("alert-cred-msg")!.className).toContain("al-ok");
      expect(q("alert-cred-refresh-error")!.textContent).toBe("Could not refresh the settings: settings unavailable");
      expect(input("alert-cred-input").value).toBe("");
    });

    it("a removed credential is reported as removed even when the refresh fails", async () => {
      await open({ ...SAVED, credentialSet: true });
      h.deleteSecret.mockResolvedValue(undefined);
      h.notificationsGet.mockRejectedValue("settings unavailable");
      await click("alert-cred-clear");
      expect(q("alert-cred-msg")!.textContent).toBe("Credential removed.");
      expect(q("alert-cred-refresh-error")!.textContent).toContain("settings unavailable");
    });

    it("a failed keychain call shows its error and no refresh error", async () => {
      await open(SAVED);
      h.setSecret.mockRejectedValue("keychain: access denied");
      await type("alert-cred-input", ["fixture", "credential", "value"].join("-"));
      await click("alert-cred-set");
      expect(q("alert-cred-msg")!.className).toContain("al-err");
      expect(q("alert-cred-refresh-error")).toBeNull();
      expect(h.notificationsGet).toHaveBeenCalledTimes(1); // only the initial load
    });

    it("disables the credential buttons and the rest while a keychain call is in flight", async () => {
      await open({ ...SAVED, credentialSet: true });
      let release: () => void = () => {};
      h.deleteSecret.mockReturnValue(new Promise<void>((res) => (release = res)));
      h.notificationsGet.mockResolvedValue({ ...SAVED, credentialSet: false });
      q("alert-cred-clear")!.click();
      await settle();
      expect(button("alert-cred-clear").disabled).toBe(true);
      expect(button("notif-channel-attention-save").disabled).toBe(true);
      expect(button("alert-save").disabled).toBe(true);
      release();
      await settle();
      expect(button("alert-save").disabled).toBe(false);
    });

    it("the panel has no way to read a credential back: it uses set, delete and a boolean", async () => {
      await open({ ...SAVED, credentialSet: true });
      expect(h.secretExists).not.toHaveBeenCalled();
    });
  });

  describe("the Mac notifier", () => {
    it("is hidden entirely when the notifier is not supported (not a Mac)", async () => {
      await open(SAVED, NOT_MAC);
      expect(q("notif-write-notifier")).toBeNull();
      expect(q("notif-notifier-status")).toBeNull();
      expect(document.body.textContent).not.toContain("Write Mac notifier config");
    });

    it("is hidden, and the rest of the panel still works, when the status cannot be read", async () => {
      h.notificationsGet.mockResolvedValue(structuredClone(SAVED));
      h.notifierStatus.mockRejectedValue("status failed");
      app = mount(Notifications, { target: document.body, props: {} });
      await settle();
      expect(q("notif-write-notifier")).toBeNull();
      expect(q("alert-server")).not.toBeNull();
    });

    it("shows the status line and the button on a Mac", async () => {
      await open(SAVED, { ...MAC, configExists: true, backupExists: true, running: false });
      expect(q("notif-notifier-status")!.textContent).toBe("ntfy-macos is installed · not running · config written · one backup kept");
      expect(button("notif-write-notifier").textContent).toBe("Write Mac notifier config");
      expect(button("notif-write-notifier").disabled).toBe(false);
    });

    it("says when the app is missing and no config exists", async () => {
      await open(SAVED, { ...MAC, appInstalled: false, running: false });
      expect(q("notif-notifier-status")!.textContent).toBe("ntfy-macos is not installed · not running · no config yet");
    });

    it("writes the config, reports the path and the backup, and refreshes the status line", async () => {
      await open(SAVED, MAC);
      h.notifierConfigWrite.mockResolvedValue({
        configPath: MAC.configPath,
        backedUp: true,
        status: { ...MAC, configExists: true, backupExists: true },
      });
      await click("notif-write-notifier");
      expect(h.notifierConfigWrite).toHaveBeenCalledTimes(1);
      expect(q("notif-write-result")!.textContent).toBe(`Wrote ${MAC.configPath}. The previous file was kept as config.yml.bak.`);
      expect(q("notif-write-result")!.className).toContain("al-ok");
      expect(q("notif-notifier-status")!.textContent).toContain("config written · one backup kept");
    });

    it("tells the user to run the installer again when the notifier is not running after the write", async () => {
      await open(SAVED, { ...MAC, running: false });
      h.notifierConfigWrite.mockResolvedValue({ configPath: MAC.configPath, backedUp: false, status: { ...MAC, configExists: true, running: false } });
      await click("notif-write-notifier");
      expect(q("notif-write-next")!.textContent).toContain("scripts/install-ntfy-macos.sh");
      expect(q("notif-write-next")!.textContent).toContain("again");
    });

    it("gives no installer hint when the notifier is already running, or before any write, or when the write fails", async () => {
      await open(SAVED, MAC);
      expect(q("notif-write-next")).toBeNull();
      h.notifierConfigWrite.mockResolvedValueOnce({ configPath: MAC.configPath, backedUp: true, status: { ...MAC, configExists: true, running: true } });
      await click("notif-write-notifier");
      expect(q("notif-write-next")).toBeNull();
      h.notifierConfigWrite.mockRejectedValueOnce("could not write the config");
      await click("notif-write-notifier");
      expect(q("notif-write-next")).toBeNull();
    });

    it("drops the hint on the next write once the notifier runs", async () => {
      await open(SAVED, { ...MAC, running: false });
      h.notifierConfigWrite.mockResolvedValueOnce({ configPath: MAC.configPath, backedUp: false, status: { ...MAC, configExists: true, running: false } });
      await click("notif-write-notifier");
      expect(q("notif-write-next")).not.toBeNull();
      h.notifierConfigWrite.mockResolvedValueOnce({ configPath: MAC.configPath, backedUp: true, status: { ...MAC, configExists: true, running: true } });
      await click("notif-write-notifier");
      expect(q("notif-write-next")).toBeNull();
    });

    it("says nothing about a backup when there was no previous file", async () => {
      await open(SAVED, MAC);
      h.notifierConfigWrite.mockResolvedValue({ configPath: MAC.configPath, backedUp: false, status: { ...MAC, configExists: true } });
      await click("notif-write-notifier");
      expect(q("notif-write-result")!.textContent).toBe(`Wrote ${MAC.configPath}.`);
    });

    it("shows Rust's reason when the write fails, as a failure", async () => {
      await open(SAVED, MAC);
      h.notifierConfigWrite.mockRejectedValue("could not write the config: permission denied");
      await click("notif-write-notifier");
      expect(q("notif-write-result")!.textContent).toBe("could not write the config: permission denied");
      expect(q("notif-write-result")!.className).toContain("al-err");
    });

    it("is disabled until a valid server is saved, and tells the user that no token is written", async () => {
      await open(BLANK, MAC);
      expect(button("notif-write-notifier").disabled).toBe(true);
      expect(document.body.textContent).toContain("ntfy-macos auth add");
      expect(document.body.textContent).toContain("hand edits are");
    });

    it("warns when the notifier has no token for the saved server, and says how to add one without showing a value", async () => {
      await open(SAVED, { ...MAC, credentialPresent: false });
      const warning = q("notif-no-token");
      expect(warning).not.toBeNull();
      expect(warning!.textContent).toContain("ntfy-macos has no token for https://ntfy.example.org");
      expect(warning!.textContent).toContain('read -rs T && ntfy-macos auth add https://ntfy.example.org "$T"; unset T');
      expect(warning!.textContent).toContain("exactly this server string");
      expect(warning!.textContent).not.toContain("<token>");
      expect(warning!.textContent).toContain("Lattice never reads it");
      expect(warning!.className).toContain("al-err");
    });

    it("does not warn when the notifier's token is present", async () => {
      await open(SAVED, { ...MAC, credentialPresent: true });
      expect(q("notif-notifier-status")).not.toBeNull();
      expect(q("notif-no-token")).toBeNull();
    });

    it("does not warn when the token was not asked (no server saved to ask for)", async () => {
      await open(BLANK, { ...MAC, credentialPresent: null });
      expect(q("notif-no-token")).toBeNull();
    });

    it("does not warn about a token when the notifier app is not installed", async () => {
      await open(SAVED, { ...MAC, appInstalled: false, credentialPresent: false });
      expect(q("notif-no-token")).toBeNull();
    });

    it("does not warn on a non-Mac, where the notifier section is hidden", async () => {
      await open(SAVED, NOT_MAC);
      expect(q("notif-no-token")).toBeNull();
    });
  });

  describe("the simulate blocked agent check", () => {
    it("runs the check and shows one line per step, attention then status, each with its result", async () => {
      h.notificationsSimulateBlocked.mockResolvedValue([
        { channel: "attention", ok: true, message: "sent" },
        { channel: "status", ok: false, message: "not sent: this channel is off" },
      ]);
      await open(SAVED);
      await click("notif-simulate");
      expect(h.notificationsSimulateBlocked).toHaveBeenCalledTimes(1);
      expect(q("notif-simulate-attention")!.textContent).toBe("Blocked on Attention: sent");
      expect(q("notif-simulate-attention")!.className).toContain("al-ok");
      expect(q("notif-simulate-status")!.textContent).toBe("Cleared on Status: not sent: this channel is off");
      expect(q("notif-simulate-status")!.className).toContain("al-note");
      expect(q("notif-simulate-error")).toBeNull();
    });

    it("shows Rust's reason and no step lines when the check is refused", async () => {
      h.notificationsSimulateBlocked.mockRejectedValue("no valid ntfy server is saved");
      await open(SAVED);
      await click("notif-simulate");
      expect(q("notif-simulate-error")!.textContent).toBe("no valid ntfy server is saved");
      expect(q("notif-simulate-attention")).toBeNull();
      expect(q("notif-simulate-status")).toBeNull();
    });

    it("is disabled until a valid server is saved", async () => {
      await open(BLANK);
      expect(button("notif-simulate").disabled).toBe(true);
    });
  });
});
