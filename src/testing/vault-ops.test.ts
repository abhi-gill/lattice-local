import { describe, it, expect } from "vitest";
import { MemoryVault } from "./memory-vault";

describe("MemoryVault ops mirror the Rust contract", () => {
  it("create rejects existing, traversal and denied paths", async () => {
    const v = new MemoryVault();
    await v.create("a.md", "x");
    await expect(v.create("a.md", "y")).rejects.toBe("target already exists");
    await expect(v.create("../x.md", "y")).rejects.toBe("path escapes vault");
    await expect(v.create(".git/config", "y")).rejects.toBe("path is not accessible");
    await expect(v.readNote(".env")).rejects.toBe("path is not accessible");
  });

  it("tree, mkdir, rename, trash", async () => {
    const v = new MemoryVault();
    v.seed("n.md", "x");
    v.mkdir("d");
    expect(v.tree().some((e) => e.path === "d" && e.isDir)).toBe(true);
    v.rename("n.md", "d/m.md");
    expect(v.has("d/m.md") && !v.has("n.md")).toBe(true);
    v.seed("o.md", "o");
    expect(() => v.rename("o.md", "d/m.md")).toThrow();
    v.trash("d/m.md");
    expect(v.has("d/m.md")).toBe(false);
    expect(v.trashed.has("d/m.md")).toBe(true);
  });
});

describe("vault-state mocks", () => {
  it("KV roundtrip, key validation, reopen hook", async () => {
    const { installMockIpc } = await import("./mock-ipc");
    await import("./mocks/vault-state");
    const { setReopenable } = await import("./mocks/vault-state");
    const ipc = await import("../ipc");
    installMockIpc();
    await ipc.setAppState("explorer:collapsed:x", "[]");
    expect(await ipc.getAppState("explorer:collapsed:x")).toBe("[]");
    await expect(ipc.setAppState("_last_vault", "/x")).rejects.toBeDefined();
    expect(await ipc.reopenLastVault()).toBeNull();
    setReopenable("/v");
    expect(await ipc.reopenLastVault()).toBe("/v");
    expect((await ipc.vaultInfo()).name).toBe("mock");
  });
});
