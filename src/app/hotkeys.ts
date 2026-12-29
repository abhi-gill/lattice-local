// Hotkey parsing, matching and the global keydown binding. Hotkey shape follows Obsidian:
// { modifiers: ("Mod"|"Ctrl"|"Meta"|"Shift"|"Alt")[], key }. Mod = Cmd on macOS, Ctrl elsewhere.
import type { Command, CommandRegistry, Hotkey } from "./CommandRegistry";

export type Platform = "mac" | "other";

export function detectPlatform(): Platform {
  return typeof navigator !== "undefined" && /^Mac/i.test(navigator.platform) ? "mac" : "other";
}

const MODIFIER_NAMES: Record<string, string> = {
  mod: "Mod",
  ctrl: "Ctrl",
  control: "Ctrl",
  meta: "Meta",
  cmd: "Meta",
  shift: "Shift",
  alt: "Alt",
  option: "Alt",
};

/** "Mod+Shift+P" -> { modifiers: ["Mod","Shift"], key: "p" }. A trailing "+" key ("Mod++") is supported. */
export function parseHotkey(spec: string): Hotkey {
  const modifiers: string[] = [];
  let rest = spec;
  for (;;) {
    const i = rest.indexOf("+");
    if (i <= 0) break;
    const head = MODIFIER_NAMES[rest.slice(0, i).toLowerCase()];
    if (!head) break;
    modifiers.push(head);
    rest = rest.slice(i + 1);
  }
  return { modifiers, key: normalizeKey(rest) };
}

function normalizeKey(key: string): string {
  return key.length === 1 ? key.toLowerCase() : key;
}

const CODE_FOR_KEY: Record<string, string> = { "\\": "Backslash", ",": "Comma", ".": "Period", "/": "Slash", ";": "Semicolon" };

function keyMatches(hk: string, e: KeyboardEvent): boolean {
  const want = normalizeKey(hk);
  if (e.key.length === 1 ? e.key.toLowerCase() === want : e.key === want) return true;
  // Shift/Alt change event.key for punctuation; fall back to the physical key.
  const code = CODE_FOR_KEY[want];
  return code !== undefined && e.code === code;
}

interface Wanted {
  meta: boolean;
  ctrl: boolean;
  alt: boolean;
  shift: boolean;
}

function wanted(hotkey: Hotkey, platform: Platform): Wanted {
  const w: Wanted = { meta: false, ctrl: false, alt: false, shift: false };
  for (const m of hotkey.modifiers) {
    if (m === "Mod") {
      if (platform === "mac") w.meta = true;
      else w.ctrl = true;
    }
    else if (m === "Meta") w.meta = true;
    else if (m === "Ctrl") w.ctrl = true;
    else if (m === "Alt") w.alt = true;
    else if (m === "Shift") w.shift = true;
  }
  return w;
}

/** Exact modifier-set match; IME composition never matches. */
export function matchesEvent(hotkey: Hotkey, e: KeyboardEvent, platform: Platform = detectPlatform()): boolean {
  if (e.isComposing) return false;
  const w = wanted(hotkey, platform);
  if (w.meta !== e.metaKey || w.ctrl !== e.ctrlKey || w.alt !== e.altKey || w.shift !== e.shiftKey) return false;
  return keyMatches(hotkey.key, e);
}

const GLYPHS: Record<string, string> = { Meta: "⌘", Shift: "⇧", Alt: "⌥", Ctrl: "⌃" };
const KEY_NAMES: Record<string, string> = { Enter: "Enter", Tab: "Tab", ArrowUp: "↑", ArrowDown: "↓", ArrowLeft: "←", ArrowRight: "→" };

/** Display hint: mac glyphs (cmd-shift-p -> "⇧⌘P") or "Ctrl+Shift+P". */
export function formatHotkey(hotkey: Hotkey, platform: Platform = detectPlatform()): string {
  const w = wanted(hotkey, platform);
  const key = KEY_NAMES[hotkey.key] ?? (hotkey.key.length === 1 ? hotkey.key.toUpperCase() : hotkey.key);
  if (platform === "mac") {
    return (w.ctrl ? GLYPHS.Ctrl : "") + (w.alt ? GLYPHS.Alt : "") + (w.shift ? GLYPHS.Shift : "") + (w.meta ? GLYPHS.Meta : "") + key;
  }
  const parts: string[] = [];
  if (w.ctrl) parts.push("Ctrl");
  if (w.meta) parts.push("Win");
  if (w.alt) parts.push("Alt");
  if (w.shift) parts.push("Shift");
  parts.push(key);
  return parts.join("+");
}

function isTextInput(el: Element | null): boolean {
  if (!el) return false;
  const tag = el.tagName;
  return tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT" || (el as HTMLElement).isContentEditable === true;
}

const isEditorScoped = (c: Command) => c.editorCallback !== undefined || c.editorCheckCallback !== undefined;
const hasPrimaryModifier = (h: Hotkey) => h.modifiers.some((m) => m === "Mod" || m === "Ctrl" || m === "Meta" || m === "Alt");

/** Pure decision used by the installer: should this command fire for an event from `target`? */
export function shouldFire(cmd: Command, hotkey: Hotkey, target: Element | null): boolean {
  const inCm = target?.closest?.(".cm-editor") != null;
  const inInput = isTextInput(target) && !inCm;
  if (inInput && !hasPrimaryModifier(hotkey)) return false;
  if (isEditorScoped(cmd) && inInput) return false;
  return true;
}

/**
 * Binds every registered command's hotkeys on keydown (capture). The first available matching command wins,
 * runs, and the event is cancelled. Skipped entirely while a modal dialog is open (the dialog owns the keys).
 */
export function installGlobalHotkeys(registry: CommandRegistry, root: Window = window, platform: Platform = detectPlatform()): () => void {
  const onKeyDown = (e: Event) => {
    const ev = e as KeyboardEvent;
    if (ev.isComposing || ev.defaultPrevented) return;
    if (ev.key === "Shift" || ev.key === "Control" || ev.key === "Alt" || ev.key === "Meta") return;
    if (root.document.querySelector('[role="dialog"][aria-modal="true"]')) return;
    const target = ev.target instanceof Element ? ev.target : null;
    for (const cmd of registry.listCommands()) {
      const hk = cmd.hotkeys?.find((h) => matchesEvent(h, ev, platform));
      if (!hk || !shouldFire(cmd, hk, target)) continue;
      if (registry.executeCommandById(cmd.id)) {
        ev.preventDefault();
        ev.stopPropagation();
        return;
      }
    }
  };
  root.addEventListener("keydown", onKeyDown, true);
  return () => root.removeEventListener("keydown", onKeyDown, true);
}
