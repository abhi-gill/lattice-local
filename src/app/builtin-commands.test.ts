import { describe, expect, it, vi } from "vitest";
import { FakeBackend } from "../model/testing-backend";
import { registerBuiltinCommands, createNewNote } from "./builtin-commands";
import { createServices } from "./services";
import { setKnownBrainCount } from "../views/brain/brain-store";
import { uiBus } from "./ui-bus";

async function setup(files: Record<string, string> = { "a.md": "a\n", "sub/b.md": "b\n", "sub/Untitled.md": "" }) {
  const services = createServices(new FakeBackend(files));
  await services.vault.load();
  const toggle = vi.fn();
  registerBuiltinCommands(services, { toggleSidebar: toggle });
  return { services, toggle };
}

describe("registerBuiltinCommands", () => {
  it("registers the expected built-in ids with unique ids", async () => {
    const { services } = await setup();
    const ids = services.commands.listCommands().map((c) => c.id);
    expect(new Set(ids).size).toBe(ids.length);
    for (const id of [
      "command-palette:open",
      "switcher:open",
      "file:new-note",
      "workspace:next-tab",
      "workspace:previous-tab",
      "workspace:close",
      "workspace:split-vertical",
      "workspace:split-horizontal",
      "app:toggle-left-sidebar",
      "app:toggle-right-sidebar",
      "editor:toggle-source-mode",
      "markdown:toggle-preview",
      "editor:follow-link",
      "brain:manage",
      "brain:switch",
      "brain:search",
      "brain:remember",
    ]) {
      expect(ids).toContain(id);
    }
  });

  it("has no hotkey conflicts among built-ins", async () => {
    const { services } = await setup();
    expect(services.commands.hotkeyConflicts()).toEqual([]);
  });

  it("is idempotent when called twice (same ids replace)", async () => {
    const { services, toggle } = await setup();
    const n = services.commands.listCommands().length;
    registerBuiltinCommands(services, { toggleSidebar: toggle });
    expect(services.commands.listCommands().length).toBe(n);
  });

  it("palette command emits openPalette on the ui bus", async () => {
    const { services } = await setup();
    const fn = vi.fn();
    const ref = uiBus.on("openPalette", fn);
    expect(services.commands.executeCommandById("command-palette:open")).toBe(true);
    expect(fn).toHaveBeenCalledTimes(1);
    uiBus.offref(ref);
  });

  it("switcher is unavailable until something subscribes", async () => {
    const { services } = await setup();
    expect(services.commands.listAvailableCommands().map((c) => c.id)).not.toContain("switcher:open");
    expect(services.commands.executeCommandById("switcher:open")).toBe(false);
    const fn = vi.fn();
    const ref = uiBus.on("openSwitcher", fn);
    expect(services.commands.executeCommandById("switcher:open")).toBe(true);
    expect(fn).toHaveBeenCalled();
    uiBus.offref(ref);
  });

  it("sidebar toggles call through to the shell", async () => {
    const { services, toggle } = await setup();
    services.commands.executeCommandById("app:toggle-left-sidebar");
    services.commands.executeCommandById("app:toggle-right-sidebar");
    expect(toggle.mock.calls).toEqual([["left"], ["right"]]);
  });

  it("new note creates a unique empty Untitled in the active file's folder and opens it", async () => {
    const { services } = await setup();
    await services.workspace.openFile(services.vault.getFileByPath("sub/b.md")!);
    await createNewNote(services);
    const f = services.vault.getFileByPath("sub/Untitled 1.md");
    expect(f).not.toBeNull();
    expect(await services.vault.read(f!)).toBe("");
    expect(services.workspace.getActiveFile()!.path).toBe("sub/Untitled 1.md");
  });

  it("new note falls back to the vault root with nothing open", async () => {
    const { services } = await setup({ "a.md": "a\n" });
    await createNewNote(services);
    expect(services.vault.getFileByPath("Untitled.md")).not.toBeNull();
  });

  it("tab cycling is unavailable with fewer than two tabs and cycles otherwise", async () => {
    const { services } = await setup();
    await services.workspace.openFile(services.vault.getFileByPath("a.md")!);
    expect(services.commands.executeCommandById("workspace:next-tab")).toBe(false);
    await services.workspace.openFile(services.vault.getFileByPath("sub/b.md")!, { newLeaf: true });
    expect(services.workspace.getActiveFile()!.path).toBe("sub/b.md");
    expect(services.commands.executeCommandById("workspace:next-tab")).toBe(true);
    expect(services.workspace.getActiveFile()!.path).toBe("a.md");
    expect(services.commands.executeCommandById("workspace:previous-tab")).toBe(true);
    expect(services.workspace.getActiveFile()!.path).toBe("sub/b.md");
  });

  it("brain:manage opens connectors and has no hotkey; brain:switch needs two brains", async () => {
    const { services } = await setup();
    const fn = vi.fn();
    const ref = uiBus.on("openConnectors", fn);
    expect(services.commands.executeCommandById("brain:manage")).toBe(true);
    expect(fn).toHaveBeenCalledTimes(1);
    uiBus.offref(ref);
    const cmds = services.commands.listCommands();
    for (const id of ["brain:manage", "brain:switch"]) {
      expect(cmds.find((c) => c.id === id)?.hotkeys ?? []).toEqual([]);
    }
    setKnownBrainCount(1);
    expect(services.commands.executeCommandById("brain:switch")).toBe(false);
  });

  it("brain:search and brain:remember have palette names, no hotkeys; remember needs the mounted dialog", async () => {
    const { services } = await setup();
    const cmds = services.commands.listCommands();
    expect(cmds.find((c) => c.id === "brain:search")?.name).toBe("Brain: search");
    expect(cmds.find((c) => c.id === "brain:remember")?.name).toBe("Brain: remember");
    for (const id of ["brain:search", "brain:remember"]) expect(cmds.find((c) => c.id === id)?.hotkeys ?? []).toEqual([]);

    const search = vi.fn();
    const sref = uiBus.on("openBrainSearch", search);
    expect(services.commands.executeCommandById("brain:search")).toBe(true);
    expect(search).toHaveBeenCalledTimes(1);
    uiBus.offref(sref);

    expect(services.commands.executeCommandById("brain:remember")).toBe(false);
    const remember = vi.fn();
    const rref = uiBus.on("openRemember", remember);
    expect(services.commands.executeCommandById("brain:remember")).toBe(true);
    expect(remember).toHaveBeenCalledTimes(1);
    uiBus.offref(rref);
    expect(services.commands.hotkeyConflicts()).toEqual([]);
  });
});
