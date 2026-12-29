// What the dashboard page really sends to Rust: every command name goes through the real ipc module with only the bottom `invoke`
// mocked. Also pins the command list to commands.list and guards that no command reads the password back.
import { beforeEach, describe, expect, it, vi } from "vitest";
import { readFileSync } from "node:fs";
import { join } from "node:path";

const seen = vi.hoisted(() => ({ calls: [] as Array<{ cmd: string; args: Record<string, unknown> }>, fail: null as unknown }));
vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async (cmd: string, args: Record<string, unknown>) => {
    seen.calls.push({ cmd, args });
    if (seen.fail) throw seen.fail;
    return { configured: true, url: "https://c.example.com", passwordSet: true, signedIn: false, blocked: null };
  }),
}));

import { DASHBOARD_COMMANDS, dashboardSettings, dashboardSource, parseDashboardError } from "./dashboard";

const root = join(__dirname, "../..");
beforeEach(() => {
  seen.calls.length = 0;
  seen.fail = null;
});

describe("dashboard ipc", () => {
  it("DASHBOARD_COMMANDS equals the dashboard_* lines of commands.list, in the capabilities and in the isolation list", () => {
    const list = readFileSync(join(root, "src-tauri/commands.list"), "utf8").split("\n").filter((l) => l.startsWith("dashboard_"));
    expect([...DASHBOARD_COMMANDS].sort()).toEqual([...list].sort());
    const caps = readFileSync(join(root, "src-tauri/capabilities/main.json"), "utf8");
    const iso = readFileSync(join(root, "dist-isolation/index.js"), "utf8");
    const lib = readFileSync(join(root, "src-tauri/src/lib.rs"), "utf8");
    for (const c of DASHBOARD_COMMANDS) {
      expect(caps).toContain(`"allow-${c.replace(/_/g, "-")}"`);
      expect(iso).toContain(`"${c}"`);
      expect(lib).toContain(`commands::dashboard::${c},`);
    }
  });

  it("no command name contains 'token' and none reads the password", () => {
    for (const c of DASHBOARD_COMMANDS) expect(c).not.toMatch(/token|get_password|password_get|reveal/i);
    expect(DASHBOARD_COMMANDS.filter((c) => c.includes("password"))).toEqual(["dashboard_password_set", "dashboard_password_clear"]);
  });

  it("sends the brain id and the arguments each command takes", async () => {
    await dashboardSettings.status("b1");
    await dashboardSettings.urlSet("b1", "https://c.example.com");
    await dashboardSettings.passwordSet("b1", "pw-value");
    await dashboardSettings.passwordClear("b1");
    await dashboardSource.get("b1");
    await dashboardSource.refresh("b1");
    await dashboardSource.history("b1", "health.brain_score", 28);
    await dashboardSource.list("b1", "pages", 50);
    expect(seen.calls.map((c) => c.cmd)).toEqual([...DASHBOARD_COMMANDS]);
    expect(seen.calls.map((c) => c.args)).toEqual([
      { brainId: "b1" },
      { brainId: "b1", url: "https://c.example.com" },
      { brainId: "b1", value: "pw-value" },
      { brainId: "b1" },
      { brainId: "b1" },
      { brainId: "b1" },
      { brainId: "b1", metric: "health.brain_score", days: 28 },
      { brainId: "b1", kind: "pages", offset: 50 },
    ]);
  });

  it("turns Rust's '[dashboard/<code>] message' into a code and drops the message", async () => {
    expect(parseDashboardError("[dashboard/bad_password] The control center refused the saved password. Set it again.")).toEqual({ code: "bad_password" });
    expect(parseDashboardError(new Error("[dashboard/rate_limited] x"))).toEqual({ code: "rate_limited" });
    expect(parseDashboardError({ code: "timeout" })).toEqual({ code: "timeout" });
    expect(parseDashboardError("something else, maybe pw-value")).toEqual({ code: "unknown" });
    expect(parseDashboardError(null)).toEqual({ code: "unknown" });
    seen.fail = "[dashboard/tls] The control center's certificate or TLS handshake was refused.";
    await expect(dashboardSource.refresh("b1")).rejects.toEqual({ code: "tls" });
  });

  it("a failing password save rejects with a code only, never the value", async () => {
    seen.fail = "[dashboard/bad_input] That value is not accepted.";
    const e = await dashboardSettings.passwordSet("b1", "pw-value-canary").catch((x: unknown) => x);
    expect(JSON.stringify(e)).not.toContain("pw-value-canary");
    expect(e).toEqual({ code: "bad_input" });
  });
});
