import { describe, it, expect, vi, beforeEach } from "vitest";

const invoke = vi.fn();
const listen = vi.fn();
vi.mock("@tauri-apps/api/core", () => ({ invoke: (...a: unknown[]) => invoke(...a) }));
vi.mock("@tauri-apps/api/event", () => ({ listen: (...a: unknown[]) => listen(...a) }));

import * as ipc from "./index";

beforeEach(() => {
  invoke.mockReset();
  listen.mockReset();
});

describe("ipc contract", () => {
  it("readNote passes path and returns the object unchanged", async () => {
    const note = { text: "x\r\n", sha256: "abc", eol: "crlf", bom: true, finalNewline: true };
    invoke.mockResolvedValue(note);
    const res = await ipc.readNote("a.md");
    expect(invoke).toHaveBeenCalledWith("vault_read", { path: "a.md" });
    expect(res).toBe(note);
    expect(res.eol).toBe("crlf");
    expect(res.bom).toBe(true);
    expect(res.finalNewline).toBe(true);
  });

  it("writeNote passes text byte-identical", async () => {
    invoke.mockResolvedValue({ sha256: "def", wrote: true });
    const text = "﻿line1\r\nline2"; // BOM, CRLF, no final newline
    await ipc.writeNote("a.md", text, "base");
    expect(invoke).toHaveBeenCalledWith("vault_write", { path: "a.md", text, baseSha256: "base" });
    const sent = invoke.mock.calls[0][1].text as string;
    expect(sent).toBe(text);
    expect(sent.charCodeAt(0)).toBe(0xfeff);
    expect(sent.endsWith("\n")).toBe(false);
  });

  it("tree/create/mkdir/rename/trash wrappers use exact command names and args", async () => {
    invoke.mockResolvedValue(undefined);
    await ipc.vaultTree();
    expect(invoke).toHaveBeenLastCalledWith("vault_tree");
    await ipc.createNote("a.md", "hi");
    expect(invoke).toHaveBeenLastCalledWith("vault_create", { path: "a.md", text: "hi" });
    await ipc.createFolder("d");
    expect(invoke).toHaveBeenLastCalledWith("vault_mkdir", { path: "d" });
    await ipc.renameEntry("a.md", "b.md");
    expect(invoke).toHaveBeenLastCalledWith("vault_rename", { from: "a.md", to: "b.md" });
    await ipc.trashEntry("b.md");
    expect(invoke).toHaveBeenLastCalledWith("vault_trash", { path: "b.md" });
  });

  it("secret wrappers call set/exists/delete", async () => {
    invoke.mockResolvedValue(undefined);
    await ipc.setSecret("brain", "id1", "v");
    expect(invoke).toHaveBeenLastCalledWith("secret_set", { kind: "brain", id: "id1", value: "v" });
    await ipc.secretExists("brain", "id1");
    expect(invoke).toHaveBeenLastCalledWith("secret_exists", { kind: "brain", id: "id1" });
    await ipc.deleteSecret("brain", "id1");
    expect(invoke).toHaveBeenLastCalledWith("secret_delete", { kind: "brain", id: "id1" });
  });

  it("exports no secret getter or token accessor", () => {
    const bad = Object.keys(ipc).filter((k) => /get.*secret|secret.*get|token/i.test(k));
    expect(bad).toEqual([]);
  });

  it("onFileChanged subscribes to vault:file-changed and returns unlisten", async () => {
    const unlisten = vi.fn();
    listen.mockResolvedValue(unlisten);
    const handler = vi.fn();
    const res = await ipc.onFileChanged(handler);
    expect(listen.mock.calls[0][0]).toBe("vault:file-changed");
    expect(res).toBe(unlisten);
    const batch = { changes: [{ path: "a.md", kind: "modified" }], overflow: false };
    listen.mock.calls[0][1]({ payload: batch });
    expect(handler).toHaveBeenCalledWith(batch);
  });

  it("vaultInfo/reopenLastVault/getAppState/setAppState use exact command names and args", async () => {
    invoke.mockResolvedValue(null);
    await ipc.vaultInfo();
    expect(invoke).toHaveBeenLastCalledWith("vault_info");
    await ipc.reopenLastVault();
    expect(invoke).toHaveBeenLastCalledWith("vault_reopen_last");
    await ipc.getAppState("k");
    expect(invoke).toHaveBeenLastCalledWith("app_state_get", { key: "k" });
    await ipc.setAppState("k", "v");
    expect(invoke).toHaveBeenLastCalledWith("app_state_set", { key: "k", value: "v" });
  });

  it("history wrappers use exact command names and args", async () => {
    await ipc.listHistory("a.md");
    expect(invoke).toHaveBeenLastCalledWith("history_list", { path: "a.md" });
    await ipc.readHistory(7);
    expect(invoke).toHaveBeenLastCalledWith("history_read", { id: 7 });
    await ipc.snapshotNow("a.md");
    expect(invoke).toHaveBeenLastCalledWith("history_snapshot", { path: "a.md" });
  });

  it("bookmarks wrappers use exact command names and args", async () => {
    invoke.mockResolvedValue("{}");
    await ipc.loadBookmarks();
    expect(invoke).toHaveBeenLastCalledWith("bookmarks_load");
    await ipc.saveBookmarks('{"items":[]}');
    expect(invoke).toHaveBeenLastCalledWith("bookmarks_save", { json: '{"items":[]}' });
  });
});
