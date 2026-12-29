// Scope + Keymap — the hotkey-scope substrate (PLGN-05). Obsidian modals/suggesters create a
// `Scope`, register key handlers on it, and the `Keymap` pushes/pops scopes as the active handler.
// Lattice's native hotkey system is separate; this is a faithful, self-contained implementation so
// plugin code (`new Scope()`, `scope.register([...], 'k', fn)`, `app.keymap.pushScope`) works and so
// a Modal/SuggestModal can route Enter/Arrow keys through its own scope.
import type { KeymapContext, KeymapEventHandler, KeymapEventListener, Modifier } from "obsidian";
import { register } from "../index";

/** Our concrete KeymapEventHandler: the registration record returned by `Scope.register`. */
interface Handler {
  modifiers: Modifier[] | null;
  key: string | null;
  func: KeymapEventListener;
  scope: Scope;
}

const MODS: readonly Modifier[] = ["Mod", "Ctrl", "Meta", "Shift", "Alt"];

/** Which physical key(s) back each Obsidian modifier on this platform (`Mod` = Meta on macOS). */
function modifierPressed(evt: { ctrlKey?: boolean; metaKey?: boolean; shiftKey?: boolean; altKey?: boolean }, mod: Modifier): boolean {
  const isMac = typeof navigator !== "undefined" && /Mac|iPhone|iPad/i.test(navigator.platform || navigator.userAgent || "");
  switch (mod) {
    case "Mod":
      return Boolean(isMac ? evt.metaKey : evt.ctrlKey);
    case "Ctrl":
      return Boolean(evt.ctrlKey);
    case "Meta":
      return Boolean(evt.metaKey);
    case "Shift":
      return Boolean(evt.shiftKey);
    case "Alt":
      return Boolean(evt.altKey);
    default:
      return false;
  }
}

export class Scope {
  /** Parent scope: unhandled keys bubble to it. */
  readonly parent?: Scope;
  private readonly handlers: Handler[] = [];

  constructor(parent?: Scope) {
    this.parent = parent;
  }

  /** Register a key handler. `modifiers`/`key` of `null` capture all. Returns the handler to unregister. */
  register(modifiers: Modifier[] | null, key: string | null, func: KeymapEventListener): KeymapEventHandler {
    const handler: Handler = { modifiers, key, func, scope: this };
    this.handlers.push(handler);
    return handler as unknown as KeymapEventHandler;
  }

  /** Remove a previously-registered handler. */
  unregister(handler: KeymapEventHandler): void {
    const i = this.handlers.indexOf(handler as unknown as Handler);
    if (i >= 0) this.handlers.splice(i, 1);
  }

  /**
   * Dispatch a keyboard event against this scope (then its parent). Returns `true` once a handler
   * claims the event by returning `false` (Obsidian's "handled, stop default" convention).
   */
  handleKey(evt: KeyboardEvent): boolean {
    for (const h of this.handlers) {
      if (h.key !== null && h.key.toLowerCase() !== evt.key.toLowerCase()) continue;
      if (h.modifiers !== null && !h.modifiers.every((m) => modifierPressed(evt, m))) continue;
      const ctx = { ...evt, key: evt.key, modifiers: (h.modifiers ?? []).join(","), vkey: evt.key } as unknown as KeymapContext;
      const result = h.func(evt, ctx);
      if (result === false) return true;
    }
    return this.parent ? this.parent.handleKey(evt) : false;
  }
}

export class Keymap {
  private readonly stack: Scope[] = [];

  /** Push a scope; it becomes the active key handler. */
  pushScope(scope: Scope): void {
    this.stack.push(scope);
  }

  /** Remove a scope from the stack (the previous scope becomes active). */
  popScope(scope: Scope): void {
    const i = this.stack.lastIndexOf(scope);
    if (i >= 0) this.stack.splice(i, 1);
  }

  /** The currently-active scope, if any. */
  get activeScope(): Scope | undefined {
    return this.stack[this.stack.length - 1];
  }

  /** True when `modifier` is held during `evt` (Mod = Cmd on macOS, Ctrl elsewhere). */
  static isModifier(evt: MouseEvent | TouchEvent | KeyboardEvent, modifier: Modifier): boolean {
    return modifierPressed(evt as unknown as { ctrlKey?: boolean; metaKey?: boolean; shiftKey?: boolean; altKey?: boolean }, modifier);
  }

  /** Translate a user event into the pane type it should open (tab/split/window), or `false`. */
  static isModEvent(evt?: MouseEvent | KeyboardEvent | null): "tab" | "split" | "window" | false {
    if (!evt) return false;
    const mod = Keymap.isModifier(evt, "Mod");
    const alt = Keymap.isModifier(evt, "Alt");
    const shift = Keymap.isModifier(evt, "Shift");
    const middleClick = (evt as MouseEvent).button === 1;
    if (mod && alt && shift) return "window";
    if (mod && alt) return "split";
    if (mod || middleClick) return "tab";
    return false;
  }
}

register("Scope", Scope);
register("Keymap", Keymap);
void MODS; // MODS documents the valid modifier set; kept for reference/extension.
