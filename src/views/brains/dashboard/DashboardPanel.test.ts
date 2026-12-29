import { afterEach, describe, expect, it } from "vitest";
import { flushSync, mount, tick, unmount } from "svelte";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import DashboardPanel from "./DashboardPanel.svelte";
import type { DashboardSettings, DashboardStatus } from "../../../ipc/dashboard";
import type { DashboardSnapshot, DashboardSource } from "./dashboard-types";

const snap: DashboardSnapshot = JSON.parse(readFileSync(join(__dirname, "../../../../fixtures/dashboard/snapshot.json"), "utf8"));
const SECRET = "owner-PASSWORD-canary-0123456789";

let app: ReturnType<typeof mount> | undefined;
/** Everything the page shows or holds: its text, and the value of every field. */
const shown = () => (document.body.textContent ?? "") + [...document.querySelectorAll("input")].map((i) => i.value).join("|");
const q = (id: string) => document.querySelector(`[data-testid="${id}"]`) as HTMLElement | null;
const text = (id: string) => q(id)?.textContent?.replace(/\s+/g, " ").trim() ?? null;
const settle = async () => {
  for (let i = 0; i < 8; i++) {
    await tick();
    await Promise.resolve();
  }
  flushSync();
};
const type = async (id: string, value: string) => {
  const el = q(id) as HTMLInputElement;
  el.value = value;
  el.dispatchEvent(new Event("input", { bubbles: true }));
  await settle();
};
const click = async (id: string) => {
  q(id)!.click();
  await settle();
};
const submit = async (id: string) => {
  (q(id)!.closest("form") as HTMLFormElement).requestSubmit();
  await settle();
};

interface Log {
  urlSets: string[];
  passwordSets: string[];
  clears: number;
  gets: number;
}

function rig(initial: Partial<DashboardStatus> = {}, failNext: { code: string } | null = null) {
  let st: DashboardStatus = { configured: false, url: null, passwordSet: false, signedIn: false, blocked: null, ...initial };
  const log: Log = { urlSets: [], passwordSets: [], clears: 0, gets: 0 };
  let fail = failNext;
  const maybeFail = () => {
    if (fail) {
      const f = fail;
      fail = null;
      throw f;
    }
  };
  const settings: DashboardSettings = {
    async status() {
      return st;
    },
    async urlSet(_b, url) {
      maybeFail();
      log.urlSets.push(url);
      st = { ...st, configured: url !== "", url: url || null, signedIn: false };
      return st;
    },
    async passwordSet(_b, value) {
      maybeFail();
      log.passwordSets.push(value);
      st = { ...st, passwordSet: true, blocked: null };
      return st;
    },
    async passwordClear() {
      log.clears++;
      st = { ...st, passwordSet: false, signedIn: false };
      return st;
    },
  };
  const source: DashboardSource = {
    async get() {
      log.gets++;
      return snap;
    },
    async refresh() {
      return snap;
    },
    async history() {
      return [];
    },
    async list() {
      return { kind: "pages", rows: [], offset: 0, limit: 50, total: 0, next_offset: null, brain_wide: true, db_error: false };
    },
  };
  return { settings, source, log, status: () => st };
}

async function render(r: ReturnType<typeof rig>) {
  app = mount(DashboardPanel, { target: document.body, props: { brainId: "b1", settings: r.settings, source: r.source, now: () => snap.now } });
  await settle();
}
afterEach(() => {
  if (app) unmount(app);
  app = undefined;
  document.body.replaceChildren();
});

describe("DashboardPanel", () => {
  it("a brain with no control center says it shows its MCP view only, and offers the settings", async () => {
    await render(rig());
    expect(text("dp-mcp-only")).toContain("MCP view only");
    expect(q("dp-url")).not.toBeNull();
    expect(q("dashboard")).toBeNull();
    expect(text("dp-status-password")).toBe("Password: not saved");
    expect(q("dp-status-session")).toBeNull();
  });

  it("saves the URL, then asks for the password before reading anything", async () => {
    const r = rig();
    await render(r);
    await type("dp-url", " https://control.example.com ");
    await submit("dp-url");
    expect(r.log.urlSets).toEqual(["https://control.example.com"]);
    expect(q("dp-mcp-only")).toBeNull();
    expect(text("dp-need-password")).toBe("No control-center password is saved for this brain.");
    expect(q("dashboard")).toBeNull();
    expect(r.log.gets).toBe(0);
  });

  it("the password is a write-only password field, emptied after the call, and nothing shows it", async () => {
    const r = rig({ configured: true, url: "https://control.example.com" });
    await render(r);
    const input = q("dp-password") as HTMLInputElement;
    expect(input.type).toBe("password");
    expect(input.autocomplete).toBe("off");
    expect((q("dp-password-save") as HTMLButtonElement).disabled).toBe(true);
    await type("dp-password", SECRET);
    await submit("dp-password");
    expect(r.log.passwordSets).toEqual([SECRET]);
    expect(input.value).toBe("");
    expect(text("dp-status-password")).toBe("Password: saved in the macOS keychain");
    expect(shown()).not.toContain(SECRET);
    expect(q("dashboard")).not.toBeNull();
    expect(r.log.gets).toBe(1);
    expect(JSON.stringify(r.status())).not.toContain(SECRET);
  });

  it("the field is emptied when the save fails, too, and the reason is the fixed text", async () => {
    const r = rig({ configured: true, url: "https://control.example.com" }, { code: "bad_input" });
    await render(r);
    await type("dp-password", SECRET);
    await submit("dp-password");
    expect((q("dp-password") as HTMLInputElement).value).toBe("");
    expect(text("dp-problem")).toBe("That value is not accepted.");
    expect(shown()).not.toContain(SECRET);
    expect(r.log.passwordSets).toEqual([]);
  });

  it("removes the password and shows the need again", async () => {
    const r = rig({ configured: true, url: "https://control.example.com", passwordSet: true });
    await render(r);
    expect(q("dashboard")).not.toBeNull();
    await click("dp-password-remove");
    expect(r.log.clears).toBe(1);
    expect(q("dashboard")).toBeNull();
    expect(text("dp-need-password")).toContain("No control-center password");
    expect((q("dp-password-remove") as HTMLButtonElement).disabled).toBe(true);
  });

  it("shows the session and why logins are stopped, in fixed words", async () => {
    await render(rig({ configured: true, url: "https://c.example.com", passwordSet: true, signedIn: false, blocked: "bad_password" }));
    expect(text("dp-status-session")).toBe("Session: not signed in");
    expect(text("dp-status-blocked")).toBe("Logins stopped: The control center refused the saved password. Set it again.");
    unmount(app!);
    document.body.replaceChildren();
    await render(rig({ configured: true, url: "https://c.example.com", passwordSet: true, signedIn: true, blocked: "rate_limited" }));
    expect(text("dp-status-session")).toBe("Session: signed in (held in memory only)");
    expect(text("dp-status-blocked")).toContain("limiting logins");
  });

  it("removing the URL goes back to the MCP view marker", async () => {
    const r = rig({ configured: true, url: "https://control.example.com", passwordSet: true });
    await render(r);
    await click("dp-url-remove");
    expect(r.log.urlSets).toEqual([""]);
    expect(text("dp-mcp-only")).toContain("MCP view only");
    expect(q("dashboard")).toBeNull();
  });

  it("a bad URL shows the fixed reason", async () => {
    const r = rig({}, { code: "bad_input" });
    await render(r);
    await type("dp-url", "http://nope.example.com");
    await submit("dp-url");
    expect(text("dp-problem")).toBe("That value is not accepted.");
    expect(q("dp-mcp-only")).not.toBeNull();
  });

  it("has no control that reads the password back", () => {
    const src = readFileSync(join(__dirname, "DashboardPanel.svelte"), "utf8");
    expect(src).not.toMatch(/getPassword|passwordGet|reveal|show password|type=\{|\.type\s*=/i);
    expect(src).not.toMatch(/localStorage|sessionStorage|document\.cookie/);
  });
});
