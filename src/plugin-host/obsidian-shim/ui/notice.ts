// Notice — Obsidian's transient toast (PLGN-05). DOM-built (createElement/textContent, never
// an HTML-string sink; L-09/D-01), appended to a shared `.notice-container` in `activeDocument.body`, styled
// by the authored `.notice` classes (ui.css). Auto-dismisses after `duration` ms (default 5000);
// `duration === 0` keeps it until the user (or `hide()`) dismisses it — exact typings parity.
import { register } from "../index";

const CONTAINER_CLASS = "notice-container";

function noticeContainer(): HTMLElement {
  const doc = (globalThis as { activeDocument?: Document }).activeDocument ?? document;
  let container = doc.body.querySelector<HTMLElement>(`.${CONTAINER_CLASS}`);
  if (!container) {
    container = doc.createElement("div");
    container.classList.add(CONTAINER_CLASS);
    doc.body.appendChild(container);
  }
  return container;
}

export class Notice {
  /** @deprecated Obsidian keeps `noticeEl` as the outer element; prefer `messageEl`. */
  readonly noticeEl: HTMLElement;
  readonly containerEl: HTMLElement;
  readonly messageEl: HTMLElement;
  private timer?: ReturnType<typeof setTimeout>;

  constructor(message: string | DocumentFragment, duration = 5000) {
    this.containerEl = noticeContainer();
    this.noticeEl = document.createElement("div");
    this.noticeEl.classList.add("notice");
    this.messageEl = document.createElement("div");
    this.messageEl.classList.add("notice-message");
    this.setMessage(message);
    this.noticeEl.appendChild(this.messageEl);
    // Clicking a notice dismisses it (Obsidian behaviour).
    this.noticeEl.addEventListener("click", () => this.hide());
    this.containerEl.appendChild(this.noticeEl);

    if (duration > 0) this.timer = setTimeout(() => this.hide(), duration);
  }

  setMessage(message: string | DocumentFragment): this {
    while (this.messageEl.firstChild) this.messageEl.removeChild(this.messageEl.firstChild);
    if (typeof message === "string") this.messageEl.textContent = message;
    else this.messageEl.appendChild(message);
    return this;
  }

  hide(): void {
    if (this.timer) clearTimeout(this.timer);
    this.timer = undefined;
    this.noticeEl.remove();
  }
}

register("Notice", Notice);
