import { describe, it, expect } from "vitest";
import commandsList from "../src-tauri/commands.list?raw";
import hook from "../dist-isolation/index.js?raw";
import raw from "../src-tauri/tauri.conf.json?raw";

const conf = JSON.parse(raw);
const sec = conf.app.security;

describe("webview CSP (DIST-03, plugin loader delta 05-04)", () => {
  it("applies exactly the Spike S1 plugin-loader delta and nothing more", () => {
    // D-02 / Spike S1: the ONLY script-src widening is the hash-pinned custom loader scheme.
    expect(sec.csp["script-src"]).toBe("'self' lattice-plugin:");
    // Assumption A3: close the form-submit / top-level navigation exfiltration channel.
    expect(sec.csp["form-action"]).toBe("'none'");
    // connect-src is unchanged and network-free: no new network origin was opened.
    expect(sec.csp["connect-src"]).toBe("ipc: http://ipc.localhost");
    expect(sec.csp["default-src"]).toBe("'self'");
    expect(sec.csp["object-src"]).toBe("'none'");
  });
  it("negative controls: no eval relaxation and no remote/blob script source", () => {
    // D-02: the loader works WITHOUT 'unsafe-eval' — it must never appear anywhere in the CSP.
    expect(JSON.stringify(sec.csp)).not.toMatch(/unsafe-eval/);
    // script-src must not gain eval, blob/data script sources, a remote host, or a wildcard.
    expect(sec.csp["script-src"]).not.toMatch(/unsafe-eval|unsafe-inline|blob:|data:|wss?:|https?:\/\/|\*/);
    for (const [k, v] of Object.entries(sec.csp)) {
      expect(String(v), k).not.toMatch(/unsafe-eval|wss?:|https:|\*/);
    }
  });
  it("keeps globals and dangerous keys off", () => {
    expect(conf.app.withGlobalTauri).toBe(false);
    expect(raw).not.toMatch(/dangerous/);
  });
  it("isolation hook allowlist mirrors commands.list", () => {
    expect(sec.pattern.use).toBe("isolation");
    const names = commandsList.split("\n").map((l: string) => l.trim()).filter(Boolean);
    // Count is dynamic — commands grow across phases; the mirror is enforced by
    // audit-capabilities (bidirectional equality). Here we assert every declared
    // command is present in the isolation hook allowlist (no missing grants).
    expect(names.length).toBeGreaterThan(0);
    for (const n of names) expect(hook).toContain('"' + n + '"');
  });
});
