import { describe, expect, it, vi } from "vitest";
import { CommandRegistry, type Editor } from "./CommandRegistry";
import { createServices } from "./services";
import { FakeBackend } from "../model/testing-backend";

const fakeEditor: Editor = { getValue: () => "doc", getSelection: () => "", replaceSelection: () => undefined };

describe("CommandRegistry", () => {
  it("adds, lists, replaces on duplicate id, and removes", () => {
    const r = new CommandRegistry();
    r.addCommand({ id: "a", name: "A", callback: () => 1 });
    r.addCommand({ id: "a", name: "A2", callback: () => 2 });
    expect(r.listCommands().map((c) => c.name)).toEqual(["A2"]);
    r.removeCommand("a");
    expect(r.listCommands()).toEqual([]);
  });

  it("runs callback and reports execution; unknown id returns false", () => {
    const r = new CommandRegistry();
    const cb = vi.fn();
    r.addCommand({ id: "a", name: "A", callback: cb });
    expect(r.executeCommandById("a")).toBe(true);
    expect(cb).toHaveBeenCalledTimes(1);
    expect(r.executeCommandById("zzz")).toBe(false);
  });

  it("checkCallback: checks first, then performs with checking=false", () => {
    const r = new CommandRegistry();
    const calls: boolean[] = [];
    let ok = true;
    r.addCommand({
      id: "c",
      name: "C",
      checkCallback: (checking) => {
        calls.push(checking);
        return ok;
      },
    });
    expect(r.executeCommandById("c")).toBe(true);
    expect(calls).toEqual([true, false]);
    ok = false;
    calls.length = 0;
    expect(r.executeCommandById("c")).toBe(false);
    expect(calls).toEqual([true]);
  });

  it("listAvailableCommands filters out commands whose check fails", () => {
    const r = new CommandRegistry();
    r.addCommand({ id: "yes", name: "Y", checkCallback: () => true });
    r.addCommand({ id: "no", name: "N", checkCallback: () => false });
    r.addCommand({ id: "cb", name: "CB", callback: () => undefined });
    expect(r.listCommands().length).toBe(3);
    expect(r.listAvailableCommands().map((c) => c.id)).toEqual(["yes", "cb"]);
  });

  it("editor commands need an editor from the provider", () => {
    const r = new CommandRegistry();
    const run = vi.fn();
    r.addCommand({ id: "e", name: "E", editorCallback: run });
    r.addCommand({ id: "ec", name: "EC", editorCheckCallback: (checking) => (checking ? true : (run("ec"), true)) });
    expect(r.executeCommandById("e")).toBe(false);
    expect(r.listAvailableCommands()).toEqual([]);
    r.setEditorProvider(() => fakeEditor);
    expect(r.listAvailableCommands().length).toBe(2);
    expect(r.executeCommandById("e")).toBe(true);
    expect(run).toHaveBeenCalledWith(fakeEditor);
    expect(r.executeCommandById("ec")).toBe(true);
  });

  it("stores hotkeys unchanged", () => {
    const r = new CommandRegistry();
    const hotkeys = [{ modifiers: ["Mod", "Shift"], key: "P" }];
    r.addCommand({ id: "h", name: "H", hotkeys, callback: () => undefined });
    expect(r.findCommand("h")?.hotkeys).toBe(hotkeys);
  });

  it("a command with no callbacks does not execute", () => {
    const r = new CommandRegistry();
    r.addCommand({ id: "x", name: "X" });
    expect(r.executeCommandById("x")).toBe(false);
  });
});

describe("createServices", () => {
  it("wires vault, buffers, workspace and an empty command registry over a fake backend", async () => {
    const s = createServices(new FakeBackend({ "a.md": "hi" }));
    await s.vault.load();
    await s.workspace.openFile(s.vault.getFileByPath("a.md")!);
    expect(s.workspace.getActiveFile()?.path).toBe("a.md");
    expect(s.commands.listCommands()).toEqual([]);
  });
});
