// Modal — Obsidian's centred dialog (PLGN-05). DOM-built (createElement/textContent, never
// an HTML-string sink; L-09/D-01). `open()` mounts `.modal-container` (holding `.modal-bg` + `.modal`) into
// `activeDocument.body` and runs `onOpen()`; `close()` runs `onClose()` and detaches. A per-modal
// `Scope` is pushed onto `app.keymap` while open (Esc closes), so plugin modals get key handling.
import type { App } from "obsidian";
import { register } from "../index";
import { Keymap, Scope } from "./scope";

export class Modal {
  readonly app: App;
  readonly scope: Scope;
  readonly containerEl: HTMLElement;
  readonly modalEl: HTMLElement;
  readonly titleEl: HTMLElement;
  readonly contentEl: HTMLElement;
  private readonly bgEl: HTMLElement;
  shouldRestoreSelection = false;
  private closeCallback?: () => unknown;

  constructor(app: App) {
    this.app = app;
    this.scope = new Scope();

    this.containerEl = document.createElement("div");
    this.containerEl.classList.add("modal-container", "mod-dim");

    this.bgEl = document.createElement("div");
    this.bgEl.classList.add("modal-bg");
    this.bgEl.addEventListener("click", () => this.close());
    this.containerEl.appendChild(this.bgEl);

    this.modalEl = document.createElement("div");
    this.modalEl.classList.add("modal");
    this.containerEl.appendChild(this.modalEl);

    const closeBtn = document.createElement("div");
    closeBtn.classList.add("modal-close-button");
    closeBtn.addEventListener("click", () => this.close());
    this.modalEl.appendChild(closeBtn);

    this.titleEl = document.createElement("div");
    this.titleEl.classList.add("modal-title");
    this.modalEl.appendChild(this.titleEl);

    this.contentEl = document.createElement("div");
    this.contentEl.classList.add("modal-content");
    this.modalEl.appendChild(this.contentEl);

    // Esc closes the modal; registered on the modal's own scope.
    this.scope.register([], "Escape", () => {
      this.close();
      return false;
    });
  }

  open(): void {
    const doc = (globalThis as { activeDocument?: Document }).activeDocument ?? document;
    doc.body.appendChild(this.containerEl);
    this.appKeymap()?.pushScope(this.scope);
    void this.onOpen();
  }

  close(): void {
    this.appKeymap()?.popScope(this.scope);
    this.onClose();
    this.containerEl.remove();
    while (this.contentEl.firstChild) this.contentEl.removeChild(this.contentEl.firstChild);
    this.closeCallback?.();
  }

  onOpen(): Promise<void> | void {}
  onClose(): void {}
  onHistoryBack(): void {
    this.close();
  }

  setTitle(title: string): this {
    this.titleEl.textContent = title;
    return this;
  }

  setContent(content: string | DocumentFragment): this {
    while (this.contentEl.firstChild) this.contentEl.removeChild(this.contentEl.firstChild);
    if (typeof content === "string") this.contentEl.textContent = content;
    else this.contentEl.appendChild(content);
    return this;
  }

  setCloseCallback(callback: () => unknown): this {
    this.closeCallback = callback;
    return this;
  }

  /** The app keymap, when the host wired one (defensive: a bare `{}` app has none). */
  private appKeymap(): Keymap | undefined {
    const km = (this.app as unknown as { keymap?: unknown })?.keymap;
    return km instanceof Keymap ? km : undefined;
  }
}

register("Modal", Modal);
