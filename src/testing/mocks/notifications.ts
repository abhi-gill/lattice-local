// Test-only mock of the LCC-17 notification commands: an in-memory registry that validates like Rust (topic charset,
// server shape) and a notifier that can be seeded. The credential is not here: it goes through the secret_* mock.
import type { ChannelId, ChannelView, NotificationsView, NotifierStatus } from "../../ipc/notifications";
import { registerMockCommand } from "../mock-ipc";

const PRIORITY: Record<ChannelId, number> = { attention: 4, review: 3, status: 2, infra: 2 };
const ORDER: ChannelId[] = ["attention", "review", "status", "infra"];
const TOPIC = /^[A-Za-z0-9_-]{1,64}$/;

const fresh = (): ChannelView[] =>
  ORDER.map((id) => ({
    id,
    enabled: false,
    topic: `lattice-${id}`,
    defaultTopic: `lattice-${id}`,
    defaultPriority: PRIORITY[id],
  }));

let server = "";
let allowPrivateNetwork = false;
let credentialSet = false;
let channels = fresh();
let notifier: NotifierStatus = unsupported();
/** Every test send, newest last: what the panel asked for. */
export const notificationTests: ChannelId[] = [];
/** Every simulated alert the "Simulate blocked agent" check tried, in order: the channel and whether it was on. */
export const simulatedAlerts: { channel: ChannelId; sent: boolean }[] = [];
export let notifierWrites = 0;
/** Make the next `notifications_test` answer this (once). */
let nextTest: { ok: boolean; message: string } | null = null;

function unsupported(): NotifierStatus {
  return { supported: false, configPath: "", configExists: false, backupExists: false, appInstalled: false, running: false, credentialPresent: null };
}

function host(): string | null {
  const m = /^https?:\/\/(\[[^\]]+\]|[^/:]+)/.exec(server);
  return m ? m[1] : null;
}

function view(): NotificationsView {
  return {
    server,
    allowPrivateNetwork,
    credentialHost: host(),
    credentialSet: credentialSet && host() !== null,
    active: host() !== null && channels.some((c) => c.enabled),
    channels: channels.map((c) => ({ ...c })),
  };
}

export const notificationsMock = {
  reset(): void {
    server = "";
    allowPrivateNetwork = false;
    credentialSet = false;
    channels = fresh();
    notifier = unsupported();
    notificationTests.length = 0;
    simulatedAlerts.length = 0;
    notifierWrites = 0;
    nextTest = null;
  },
  seed(s: { server?: string; credentialSet?: boolean; channels?: Partial<Record<ChannelId, { enabled?: boolean; topic?: string }>> }): void {
    if (s.server !== undefined) server = s.server;
    if (s.credentialSet !== undefined) credentialSet = s.credentialSet;
    for (const c of channels) Object.assign(c, s.channels?.[c.id] ?? {});
  },
  seedNotifier(s: Partial<NotifierStatus>): void {
    notifier = { ...unsupported(), supported: true, configPath: "/Users/test/.config/ntfy-macos/config.yml", ...s };
  },
  failNextTest(message: string): void {
    nextTest = { ok: false, message };
  },
};

registerMockCommand("notifications_get", () => view());

registerMockCommand("notifications_server_set", (a) => {
  const input = a.input as { server: string; allowPrivateNetwork: boolean };
  if (input.server !== "" && !/^https:\/\/[^/\s?#@]+(\/[^\s?#]*)?$/.test(input.server)) {
    throw "invalid ntfy server: not a plain https address";
  }
  server = input.server.replace(/\/$/, "");
  allowPrivateNetwork = input.allowPrivateNetwork;
  return view();
});

registerMockCommand("notifications_channel_set", (a) => {
  const input = a.input as { id: ChannelId; enabled: boolean; topic: string };
  const c = channels.find((x) => x.id === input.id);
  if (!c) throw "unknown channel";
  if (!TOPIC.test(input.topic)) throw "topic must be 1-64 characters of A-Z a-z 0-9 _ -";
  c.enabled = input.enabled;
  c.topic = input.topic;
  return view();
});

registerMockCommand("notifications_test", (a) => {
  if (host() === null) throw "no valid ntfy server is saved";
  notificationTests.push(a.channel as ChannelId);
  const out = nextTest ?? { ok: true, message: "sent" };
  nextTest = null;
  return out;
});

registerMockCommand("notifications_simulate_blocked", () => {
  if (host() === null) throw "no valid ntfy server is saved";
  return (["attention", "status"] as const).map((channel) => {
    const sent = channels.find((c) => c.id === channel)?.enabled ?? false;
    simulatedAlerts.push({ channel, sent });
    return sent
      ? { channel, ok: true, message: "sent" }
      : { channel, ok: false, message: "not sent: this channel is off" };
  });
});

registerMockCommand("notifier_status", () => ({ ...notifier }));

registerMockCommand("notifier_config_write", () => {
  if (!notifier.supported) throw "the notifier config is written on a Mac only";
  notifierWrites += 1;
  const backedUp = notifier.configExists;
  notifier = { ...notifier, configExists: true, backupExists: notifier.backupExists || backedUp };
  return { configPath: notifier.configPath, backedUp, status: { ...notifier } };
});
