import { afterEach, describe, expect, it, vi } from "vitest";
import { CommandRegistry, type Command } from "./CommandRegistry";
import { formatHotkey, installGlobalHotkeys, matchesEvent, parseHotkey, shouldFire } from "./hotkeys";

const ev = (init: KeyboardEventInit & { key: string }) => new KeyboardEvent("keydown", { bubbles: true, cancelable: true, ...init });

describe("parseHotkey", () => {
  it("parses modifiers and lowercases letters", () => {
    expect(parseHotkey("Mod+Shift+P")).toEqual({ modifiers: ["Mod", "Shift"], key: "p" });
  });
  it("preserves named and punctuation keys", () => {
    expect(parseHotkey("Ctrl+Tab")).toEqual({ modifiers: ["Ctrl"], key: "Tab" });
    expect(parseHotkey("Mod+ArrowUp").key).toBe("ArrowUp");
    expect(parseHotkey("Mod+\\").key).toBe("\\");
    expect(parseHotkey("Mod+,").key).toBe(",");
    expect(parseHotkey("Mod++").key).toBe("+");
  });
});

describe("matchesEvent", () => {
  const p = parseHotkey("Mod+P");
  it("Mod is Meta on mac and Ctrl elsewhere", () => {
    expect(matchesEvent(p, ev({ key: "p", metaKey: true }), "mac")).toBe(true);
    expect(matchesEvent(p, ev({ key: "p", ctrlKey: true }), "mac")).toBe(false);
    expect(matchesEvent(p, ev({ key: "p", ctrlKey: true }), "other")).toBe(true);
    expect(matchesEvent(p, ev({ key: "p", metaKey: true }), "other")).toBe(false);
  });
  it("requires the exact modifier set", () => {
    expect(matchesEvent(p, ev({ key: "p", metaKey: true, shiftKey: true }), "mac")).toBe(false);
    expect(matchesEvent(p, ev({ key: "p", metaKey: true, altKey: true }), "mac")).toBe(false);
    expect(matchesEvent(p, ev({ key: "p" }), "mac")).toBe(false);
  });
  it("is case-insensitive for letters (Shift+letter)", () => {
    const hk = parseHotkey("Mod+Shift+P");
    expect(matchesEvent(hk, ev({ key: "P", metaKey: true, shiftKey: true }), "mac")).toBe(true);
  });
  it("falls back to the physical key for shifted punctuation", () => {
    const hk = parseHotkey("Mod+Shift+\\");
    expect(matchesEvent(hk, ev({ key: "|", code: "Backslash", metaKey: true, shiftKey: true }), "mac")).toBe(true);
  });
  it("ignores IME composition", () => {
    expect(matchesEvent(p, ev({ key: "p", metaKey: true, isComposing: true }), "mac")).toBe(false);
  });
  it("matches Ctrl+Tab on mac without Meta", () => {
    expect(matchesEvent(parseHotkey("Ctrl+Tab"), ev({ key: "Tab", ctrlKey: true }), "mac")).toBe(true);
  });
});

describe("formatHotkey", () => {
  it("uses glyphs on mac and words elsewhere", () => {
    expect(formatHotkey(parseHotkey("Mod+Shift+P"), "mac")).toBe("⇧⌘P");
    expect(formatHotkey(parseHotkey("Mod+Shift+P"), "other")).toBe("Ctrl+Shift+P");
  });
});

describe("shouldFire", () => {
  const cb: Command = { id: "a", name: "A", callback: () => undefined };
  const ed: Command = { id: "b", name: "B", editorCallback: () => undefined };
  afterEach(() => (document.body.replaceChildren()));
  it("blocks plain-key hotkeys inside inputs but allows Mod hotkeys", () => {
    const input = document.createElement("input");
    document.body.append(input);
    expect(shouldFire(cb, { modifiers: [], key: "j" }, input)).toBe(false);
    expect(shouldFire(cb, { modifiers: ["Shift"], key: "j" }, input)).toBe(false);
    expect(shouldFire(cb, { modifiers: ["Mod"], key: "j" }, input)).toBe(true);
  });
  it("editor-scoped commands fire in .cm-editor or with no input focused, not in plain inputs", () => {
    const input = document.createElement("textarea");
    const cm = document.createElement("div");
    cm.className = "cm-editor";
    const content = document.createElement("div");
    content.contentEditable = "true";
    cm.append(content);
    document.body.append(input, cm);
    const hk = { modifiers: ["Mod"], key: "b" };
    expect(shouldFire(ed, hk, input)).toBe(false);
    expect(shouldFire(ed, hk, content)).toBe(true);
    expect(shouldFire(ed, hk, document.body)).toBe(true);
  });
});

describe("installGlobalHotkeys", () => {
  afterEach(() => (document.body.replaceChildren()));
  function setup() {
    const reg = new CommandRegistry();
    const first = vi.fn();
    const second = vi.fn();
    reg.addCommand({ id: "one", name: "One", hotkeys: [{ modifiers: ["Mod"], key: "K" }], callback: first });
    reg.addCommand({ id: "two", name: "Two", hotkeys: [{ modifiers: ["Mod"], key: "k" }], callback: second });
    return { reg, first, second };
  }
  it("runs the earliest-registered match, preventDefaults, and uninstalls", () => {
    const { reg, first, second } = setup();
    const off = installGlobalHotkeys(reg, window, "other");
    const e = ev({ key: "k", ctrlKey: true });
    document.body.dispatchEvent(e);
    expect(first).toHaveBeenCalledTimes(1);
    expect(second).not.toHaveBeenCalled();
    expect(e.defaultPrevented).toBe(true);
    off();
    document.body.dispatchEvent(ev({ key: "k", ctrlKey: true }));
    expect(first).toHaveBeenCalledTimes(1);
  });
  it("exposes conflicts", () => {
    const { reg } = setup();
    expect(reg.hotkeyConflicts()).toEqual([{ hotkey: "Mod+k", ids: ["one", "two"] }]);
  });
  it("skips unavailable commands and falls through to the next", () => {
    const reg = new CommandRegistry();
    const run = vi.fn();
    reg.addCommand({ id: "n", name: "N", hotkeys: [{ modifiers: ["Mod"], key: "k" }], checkCallback: () => false });
    reg.addCommand({ id: "y", name: "Y", hotkeys: [{ modifiers: ["Mod"], key: "k" }], callback: run });
    installGlobalHotkeys(reg, window, "other");
    document.body.dispatchEvent(ev({ key: "k", ctrlKey: true }));
    expect(run).toHaveBeenCalled();
  });
  it("does nothing while a modal dialog is open", () => {
    const { reg, first } = setup();
    const off = installGlobalHotkeys(reg, window, "other");
    const d = document.createElement("div");
    d.setAttribute("role", "dialog");
    d.setAttribute("aria-modal", "true");
    document.body.append(d);
    d.dispatchEvent(ev({ key: "k", ctrlKey: true }));
    expect(first).not.toHaveBeenCalled();
    off();
  });
  it("does not fire plain-letter hotkeys typed in an input", () => {
    const reg = new CommandRegistry();
    const run = vi.fn();
    reg.addCommand({ id: "p", name: "P", hotkeys: [{ modifiers: [], key: "j" }], callback: run });
    const off = installGlobalHotkeys(reg, window, "other");
    const input = document.createElement("input");
    document.body.append(input);
    input.dispatchEvent(ev({ key: "j" }));
    expect(run).not.toHaveBeenCalled();
    document.body.dispatchEvent(ev({ key: "j" }));
    expect(run).toHaveBeenCalledTimes(1);
    off();
  });
  it("ignores keys during IME composition", () => {
    const { reg, first } = setup();
    const off = installGlobalHotkeys(reg, window, "other");
    document.body.dispatchEvent(ev({ key: "k", ctrlKey: true, isComposing: true }));
    expect(first).not.toHaveBeenCalled();
    off();
  });
});
