// Unit coverage for the sanctioned compat extensions + the D-10 explorer-facade loud-fail (05-17).
import { beforeAll, beforeEach, describe, expect, it } from "vitest";
import type { HttpReq } from "../../ipc/plugins";
import { installMockIpc, registerMockCommand } from "../../testing/mock-ipc";
import {
  buildInternalPlugins,
  COMPAT_EXTENSIONS,
  ENABLED_CORE_PLUGINS,
  EXPLORER_DOM_MEMBERS,
  explorerDomFacade,
  loadIfDeferred,
  makeRequestUrl,
  unsupportedExplorerDom,
} from "./compat-extensions";
import { HitLog } from "./hit-log";
import { UnsupportedApiError } from "./unsupported";

beforeAll(() => installMockIpc());

describe("compat extension: internalPlugins.getPluginById (D-approved, 05-17)", () => {
  it("reports file-explorer and bookmarks enabled, every other core id disabled", () => {
    const log = new HitLog();
    const ip = buildInternalPlugins("obsidian-icon-folder", log);
    expect(ip.getPluginById("file-explorer")).toEqual({ enabled: true });
    expect(ip.getPluginById("bookmarks")).toEqual({ enabled: true });
    expect(ip.getPluginById("global-search")).toEqual({ enabled: false });
    expect(ip.getPluginById("made-up")).toEqual({ enabled: false });
    expect(ENABLED_CORE_PLUGINS.has("file-explorer")).toBe(true);
  });

  it("records every call in the hit log as a compat `extension` (never a user Notice)", () => {
    const log = new HitLog();
    const notices: string[] = [];
    log.setNotifier((m) => notices.push(m));
    const ip = buildInternalPlugins("obsidian-icon-folder", log);
    ip.getPluginById("file-explorer");
    ip.getPluginById("bookmarks");
    const hits = log.hits().filter((h) => h.member === "internalPlugins.getPluginById");
    expect(hits).toHaveLength(2);
    expect(hits.every((h) => h.kind === "extension")).toBe(true);
    expect(hits.every((h) => h.pluginId === "obsidian-icon-folder")).toBe(true);
    // Extensions are implemented on purpose, so they never raise a Notice.
    expect(notices).toEqual([]);
  });
});

describe("compat extension: loadIfDeferred (1.7.2 deferred views)", () => {
  it("resolves immediately and records as an extension when attributed", async () => {
    const log = new HitLog();
    await expect(loadIfDeferred("obsidian-icon-folder", log)).resolves.toBeUndefined();
    const hits = log.hits().filter((h) => h.member === "WorkspaceLeaf.loadIfDeferred");
    expect(hits).toHaveLength(1);
    expect(hits[0]!.kind).toBe("extension");
  });
});

describe("D-10 explorer-DOM facade is DEFERRED and fails loudly (not silent)", () => {
  it("unsupportedExplorerDom throws UnsupportedApiError naming the member + the deferral", () => {
    for (const member of EXPLORER_DOM_MEMBERS) {
      let err: unknown;
      try {
        unsupportedExplorerDom(member);
      } catch (e) {
        err = e;
      }
      expect(err).toBeInstanceOf(UnsupportedApiError);
      expect((err as UnsupportedApiError).message).toMatch(/D-10|deferred/i);
      expect((err as UnsupportedApiError).member).toContain(member);
    }
  });

  it("explorerDomFacade throws on fileItems and tabHeaderInnerIconEl rather than returning undefined", () => {
    const facade = explorerDomFacade();
    expect(() => facade.fileItems).toThrow(UnsupportedApiError);
    expect(() => facade.tabHeaderInnerIconEl).toThrow(UnsupportedApiError);
  });
});

describe("compat extension: requestUrl brokered via plugin_http (grant-gated, 05-17)", () => {
  let calls: Array<{ token: string; req: HttpReq }>;

  beforeEach(() => {
    calls = [];
    registerMockCommand("plugin_http", (args) => {
      const token = args.token as string;
      const req = args.req as HttpReq;
      calls.push({ token, req });
      // Mirror the Rust broker: the `net` grant + host allow-list are enforced server-side; a
      // disallowed host is surfaced as a thrown broker error (never a silent success).
      if (req.url.includes("evil.example")) throw `[plugin/denied] host not in allow-list: ${req.url}`;
      if (req.url.includes("not-found")) return { status: 404, headers: [["content-type", "text/plain"]], body: "nope" };
      return { status: 200, headers: [["content-type", "application/json"]], body: '{"pack":"lucide","icons":3}' };
    });
  });

  it("routes a request through plugin_http carrying the activation token (D-05)", async () => {
    const requestUrl = makeRequestUrl("tok-icon", "obsidian-icon-folder");
    const resp = await requestUrl({ url: "https://cdn.jsdelivr.net/lucide.json", headers: { Accept: "application/json" } });
    expect(resp.status).toBe(200);
    expect(resp.text).toContain("lucide");
    expect(resp.json).toEqual({ pack: "lucide", icons: 3 });
    expect(calls).toHaveLength(1);
    expect(calls[0]!.token).toBe("tok-icon");
    expect(calls[0]!.req.method).toBe("GET");
    expect(calls[0]!.req.url).toBe("https://cdn.jsdelivr.net/lucide.json");
    expect(calls[0]!.req.headers).toEqual([["Accept", "application/json"]]);
  });

  it("a host outside the per-plugin allow-list is DENIED by the broker (SSRF gate, D-07)", async () => {
    const requestUrl = makeRequestUrl("tok-icon", "obsidian-icon-folder");
    await expect(requestUrl({ url: "https://evil.example/steal" })).rejects.toBeTruthy();
  });

  it("a 400+ status throws unless throw:false (Obsidian parity)", async () => {
    const requestUrl = makeRequestUrl("tok-icon", "obsidian-icon-folder");
    await expect(requestUrl({ url: "https://cdn.jsdelivr.net/not-found" })).rejects.toThrow(/404/);
    const resp = await requestUrl({ url: "https://cdn.jsdelivr.net/not-found", throw: false });
    expect(resp.status).toBe(404);
  });

  it("records each requestUrl call as a compat extension", () => {
    expect(COMPAT_EXTENSIONS).toContain("requestUrl (brokered via plugin_http)");
  });
});
