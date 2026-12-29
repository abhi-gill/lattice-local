import { describe, it, expect, beforeEach } from "vitest";
import { installMockIpc } from "./mock-ipc";
import { notificationsMock, notificationTests } from "./mocks/notifications";
import {
  CHANNEL_IDS,
  notificationsChannelSet,
  notificationsGet,
  notificationsServerSet,
  notificationsTest,
  notifierConfigWrite,
  notifierStatus,
} from "../ipc/notifications";

describe("notifications ipc + mock", () => {
  beforeEach(() => {
    installMockIpc();
    notificationsMock.reset();
  });

  it("returns four channels in order with the default topics and priorities", async () => {
    const v = await notificationsGet();
    expect(v.channels.map((c) => c.id)).toEqual([...CHANNEL_IDS]);
    expect(v.channels.map((c) => c.topic)).toEqual(["lattice-attention", "lattice-review", "lattice-status", "lattice-infra"]);
    expect(v.channels.map((c) => c.defaultPriority)).toEqual([4, 3, 2, 2]);
    expect(v.credentialHost).toBeNull();
    expect(v.active).toBe(false);
  });

  it("saves a server and a channel, and rejects a bad topic or server", async () => {
    const v = await notificationsServerSet({ server: "https://ntfy.example.test/", allowPrivateNetwork: false });
    expect(v.server).toBe("https://ntfy.example.test");
    expect(v.credentialHost).toBe("ntfy.example.test");
    await expect(notificationsServerSet({ server: "ftp://x", allowPrivateNetwork: false })).rejects.toMatch(/invalid ntfy server/);
    const w = await notificationsChannelSet({ id: "review", enabled: true, topic: "my-review" });
    expect(w.channels[1]).toMatchObject({ id: "review", enabled: true, topic: "my-review" });
    expect(w.active).toBe(true);
    await expect(notificationsChannelSet({ id: "review", enabled: true, topic: "bad topic" })).rejects.toMatch(/topic must be/);
  });

  it("sends a test to a channel and reports a failure as ok:false", async () => {
    await expect(notificationsTest("status")).rejects.toMatch(/no valid ntfy server/);
    await notificationsServerSet({ server: "https://ntfy.example.test", allowPrivateNetwork: false });
    expect(await notificationsTest("status")).toEqual({ ok: true, message: "sent" });
    notificationsMock.failNextTest("the server answered 403");
    expect(await notificationsTest("infra")).toEqual({ ok: false, message: "the server answered 403" });
    expect(notificationTests).toEqual(["status", "infra"]);
  });

  it("reports the notifier status and keeps one backup on a second write", async () => {
    expect((await notifierStatus()).supported).toBe(false);
    notificationsMock.seedNotifier({ appInstalled: true, running: true });
    const first = await notifierConfigWrite();
    expect(first.backedUp).toBe(false);
    const second = await notifierConfigWrite();
    expect(second.backedUp).toBe(true);
    expect(second.status).toMatchObject({ configExists: true, backupExists: true, appInstalled: true, running: true });
  });
});
