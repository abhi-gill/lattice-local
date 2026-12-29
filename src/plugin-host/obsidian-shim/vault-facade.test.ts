import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import type { FsOp } from "../../ipc/plugins";
import { Vault } from "../../model/Vault";
import { FakeBackend } from "../../model/testing-backend";
import { installMockIpc, registerMockCommand } from "../../testing/mock-ipc";
import { VaultAdapter } from "./adapter";
import { UnsupportedApiError } from "./unsupported";
import { VaultFacade } from "./vault-facade";

beforeAll(() => installMockIpc());

const TOKEN = "tok-abc123";
const BASE_PATH = "/Users/owner/vault";

async function makeFacade(initial: Record<string, string>): Promise<{ facade: VaultFacade; vault: Vault; backend: FakeBackend }> {
  const backend = new FakeBackend(initial);
  const vault = new Vault(backend);
  await vault.load();
  const adapter = new VaultAdapter({ token: TOKEN, basePath: BASE_PATH });
  const facade = new VaultFacade({ vault, adapter });
  return { facade, vault, backend };
}

describe("VaultFacade over the Phase 1 model Vault", () => {
  it("reads note text through the model", async () => {
    const { facade } = await makeFacade({ "note.md": "hello" });
    const file = facade.getFileByPath("note.md")!;
    expect(file).not.toBeNull();
    expect(await facade.read(file)).toBe("hello");
  });

  it("modify round-trips through the sha/WriteLog model and fires the modify event", async () => {
    const { facade, backend } = await makeFacade({ "note.md": "hello" });
    const file = facade.getFileByPath("note.md")!;
    const seen: unknown[] = [];
    facade.on("modify", (f) => seen.push(f));

    await facade.modify(file, "goodbye");

    expect(await facade.read(file)).toBe("goodbye");
    expect(backend.count("write:note.md")).toBe(1); // went through the model write path
    expect(seen).toContain(file);
  });

  it("process reads current contents, transforms, and writes back (no re-serialise, reuses modify)", async () => {
    const { facade, backend } = await makeFacade({ "note.md": "one" });
    const file = facade.getFileByPath("note.md")!;

    const result = await facade.process(file, (data) => `${data}-two`);

    expect(result).toBe("one-two");
    expect(await facade.read(file)).toBe("one-two");
    expect(backend.count("write:note.md")).toBe(1);
  });

  it("offref stops a subscription so the model no longer delivers it", async () => {
    const { facade } = await makeFacade({ "note.md": "x" });
    const file = facade.getFileByPath("note.md")!;
    const cb = vi.fn();
    const ref = facade.on("modify", cb);
    facade.offref(ref);
    await facade.modify(file, "y");
    expect(cb).not.toHaveBeenCalled();
  });

  it("exposes getName/configDir and derives getFullPath from the adapter base path", async () => {
    const { facade } = await makeFacade({});
    expect(facade.getName()).toBe("vault");
    expect(facade.configDir).toBe(".obsidian");
    expect(facade.adapter.getBasePath()).toBe(BASE_PATH);
    expect(facade.adapter.getFullPath("sub/a.md")).toBe(`${BASE_PATH}/sub/a.md`);
  });

  it("binary I/O is a LOUD stub (never silent) pending the plugin_fs broker (05-07)", async () => {
    const { facade } = await makeFacade({ "note.md": "x" });
    const file = facade.getFileByPath("note.md")!;
    expect(() => facade.readBinary(file)).toThrow(UnsupportedApiError);
    expect(() => facade.createBinary("b.bin", new ArrayBuffer(1))).toThrow(UnsupportedApiError);
    expect(() => facade.modifyBinary(file, new ArrayBuffer(1))).toThrow(UnsupportedApiError);
  });
});

describe("VaultAdapter brokers through plugin_fs with the activation token (D-05)", () => {
  let calls: Array<{ token: string; op: FsOp }>;

  beforeEach(() => {
    calls = [];
    registerMockCommand("plugin_fs", (args) => {
      calls.push({ token: args.token as string, op: args.op as FsOp });
      const op = args.op as FsOp;
      if (op.op === "exists") return { exists: true };
      if (op.op === "read") return { contents: "from-broker" };
      if (op.op === "list") return { entries: ["packs/lucide/", "theme.css", "readme.md"] };
      return {};
    });
  });

  it("write routes to plugin_fs carrying the token and the write op", async () => {
    const adapter = new VaultAdapter({ token: TOKEN, basePath: BASE_PATH });
    await adapter.write("sub/raw.txt", "payload");

    expect(calls).toHaveLength(1);
    expect(calls[0]!.token).toBe(TOKEN);
    expect(calls[0]!.op).toEqual({ op: "write", path: "sub/raw.txt", contents: "payload" });
  });

  it("read/exists return the broker payload", async () => {
    const adapter = new VaultAdapter({ token: TOKEN, basePath: BASE_PATH });
    expect(await adapter.read("a.md")).toBe("from-broker");
    expect(await adapter.exists("a.md")).toBe(true);
    expect(calls.map((c) => c.op.op)).toEqual(["read", "exists"]);
    expect(calls.every((c) => c.token === TOKEN)).toBe(true);
  });

  it("list routes to plugin_fs with the token and splits entries into {files, folders} (05-17)", async () => {
    const adapter = new VaultAdapter({ token: TOKEN, basePath: BASE_PATH });
    const listed = await adapter.list(".obsidian/icons");
    // icon-folder reads `.folders` for icon packs; a trailing-slash entry is a folder, others files.
    expect(listed.folders).toEqual(["packs/lucide"]);
    expect(listed.files).toEqual(["theme.css", "readme.md"]);
    expect(calls).toHaveLength(1);
    expect(calls[0]!.token).toBe(TOKEN);
    expect(calls[0]!.op).toEqual({ op: "list", path: ".obsidian/icons" });
  });

  it("ops with no broker backing yet are LOUD stubs (append/stat/rmdir/copy/binary)", () => {
    const adapter = new VaultAdapter({ token: TOKEN, basePath: BASE_PATH });
    expect(() => adapter.append("a", "b")).toThrow(UnsupportedApiError);
    expect(() => adapter.stat("a")).toThrow(UnsupportedApiError);
    expect(() => adapter.rmdir("a", true)).toThrow(UnsupportedApiError);
    expect(() => adapter.copy("a", "b")).toThrow(UnsupportedApiError);
    expect(() => adapter.readBinary("a")).toThrow(UnsupportedApiError);
    expect(() => adapter.writeBinary("a", new ArrayBuffer(1))).toThrow(UnsupportedApiError);
    expect(calls).toHaveLength(0);
  });
});
