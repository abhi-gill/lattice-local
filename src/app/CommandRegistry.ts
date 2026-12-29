// Registry using exactly Obsidian's Command fields. Hotkey parsing/binding lives in plan 01-21.

export interface Hotkey {
  modifiers: string[];
  key: string;
}

/** Minimal editor adapter handed to editor commands; the full adapter arrives with the UI plans. */
export interface Editor {
  getValue(): string;
  getSelection(): string;
  replaceSelection(text: string): void;
}

export interface Command {
  id: string;
  name: string;
  icon?: string;
  hotkeys?: Hotkey[];
  callback?: () => unknown;
  checkCallback?: (checking: boolean) => boolean | void;
  editorCallback?: (editor: Editor, ctx?: unknown) => unknown;
  editorCheckCallback?: (checking: boolean, editor: Editor, ctx?: unknown) => boolean | void;
}

export class CommandRegistry {
  private commands = new Map<string, Command>();
  private editorProvider: (() => Editor | null) | null = null;

  setEditorProvider(fn: (() => Editor | null) | null): void {
    this.editorProvider = fn;
  }

  /** Clears the provider only if it is still `fn` (a newer view may have replaced it). */
  clearEditorProvider(fn: () => Editor | null): void {
    if (this.editorProvider === fn) this.editorProvider = null;
  }

  addCommand(cmd: Command): Command {
    this.commands.set(cmd.id, cmd);
    return cmd;
  }

  removeCommand(id: string): void {
    this.commands.delete(id);
  }

  findCommand(id: string): Command | undefined {
    return this.commands.get(id);
  }

  listCommands(): Command[] {
    return [...this.commands.values()];
  }

  /** Hotkeys claimed by more than one command (first-registered wins at dispatch). For a later settings UI. */
  hotkeyConflicts(): { hotkey: string; ids: string[] }[] {
    const by = new Map<string, string[]>();
    for (const c of this.commands.values()) {
      for (const h of c.hotkeys ?? []) {
        const sig = [...new Set(h.modifiers)].sort().concat(h.key.length === 1 ? h.key.toLowerCase() : h.key).join("+");
        const ids = by.get(sig) ?? [];
        if (!ids.includes(c.id)) ids.push(c.id);
        by.set(sig, ids);
      }
    }
    return [...by].filter(([, ids]) => ids.length > 1).map(([hotkey, ids]) => ({ hotkey, ids }));
  }

  private editor(): Editor | null {
    return this.editorProvider?.() ?? null;
  }

  private isAvailable(cmd: Command): boolean {
    if (cmd.callback) return true;
    if (cmd.checkCallback) return cmd.checkCallback(true) === true;
    if (cmd.editorCallback) return this.editor() !== null;
    if (cmd.editorCheckCallback) {
      const ed = this.editor();
      return ed !== null && cmd.editorCheckCallback(true, ed) === true;
    }
    return false;
  }

  listAvailableCommands(): Command[] {
    return this.listCommands().filter((c) => this.isAvailable(c));
  }

  /** Returns whether a command ran. Unknown id or unavailable command returns false. */
  executeCommandById(id: string): boolean {
    const cmd = this.commands.get(id);
    if (!cmd) return false;
    if (cmd.callback) {
      cmd.callback();
      return true;
    }
    if (cmd.checkCallback) {
      if (cmd.checkCallback(true) !== true) return false;
      cmd.checkCallback(false);
      return true;
    }
    const ed = this.editor();
    if (cmd.editorCallback) {
      if (!ed) return false;
      cmd.editorCallback(ed);
      return true;
    }
    if (cmd.editorCheckCallback) {
      if (!ed || cmd.editorCheckCallback(true, ed) !== true) return false;
      cmd.editorCheckCallback(false, ed);
      return true;
    }
    return false;
  }
}
