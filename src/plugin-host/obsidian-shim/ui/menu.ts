// Menu + MenuItem — Obsidian's context menu (PLGN-05). DOM-built (createElement/textContent, never
// an HTML-string sink; L-09/D-01), styled by the authored `.menu`/`.menu-item` classes (ui.css). Project-
// manager builds ~15 of these; obsidian-git uses them for file actions. `showAtMouseEvent`/
// `showAtPosition` mount it into `activeDocument.body`; clicking the backdrop or an item hides it.
import type { IconName, MenuPositionDef } from "obsidian";
import { register } from "../index";
import { setIcon } from "./icons";

export class MenuItem {
  readonly dom: HTMLElement;
  private readonly iconEl: HTMLElement;
  private readonly titleEl: HTMLElement;
  private clickCb?: (evt: MouseEvent | KeyboardEvent) => unknown;
  private readonly onSelect: () => void;

  constructor(onSelect: () => void) {
    this.onSelect = onSelect;
    this.dom = document.createElement("div");
    this.dom.classList.add("menu-item");
    this.iconEl = document.createElement("div");
    this.iconEl.classList.add("menu-item-icon");
    this.titleEl = document.createElement("div");
    this.titleEl.classList.add("menu-item-title");
    this.dom.appendChild(this.iconEl);
    this.dom.appendChild(this.titleEl);
    this.dom.addEventListener("click", (e) => {
      if (this.dom.hasAttribute("disabled")) return;
      this.clickCb?.(e);
      this.onSelect();
    });
  }

  setTitle(title: string | DocumentFragment): this {
    while (this.titleEl.firstChild) this.titleEl.removeChild(this.titleEl.firstChild);
    if (typeof title === "string") this.titleEl.textContent = title;
    else this.titleEl.appendChild(title);
    return this;
  }
  setIcon(icon: IconName | null): this {
    if (icon) setIcon(this.iconEl, icon);
    else while (this.iconEl.firstChild) this.iconEl.removeChild(this.iconEl.firstChild);
    return this;
  }
  setChecked(checked: boolean | null): this {
    this.dom.classList.toggle("is-checked", checked === true);
    return this;
  }
  setDisabled(disabled: boolean): this {
    this.dom.toggleAttribute("disabled", disabled);
    this.dom.classList.toggle("is-disabled", disabled);
    return this;
  }
  setWarning(isWarning: boolean): this {
    this.dom.classList.toggle("is-warning", isWarning);
    return this;
  }
  setIsLabel(isLabel: boolean): this {
    this.dom.classList.toggle("is-label", isLabel);
    return this;
  }
  setSection(section: string): this {
    this.dom.setAttribute("data-section", section);
    return this;
  }
  onClick(callback: (evt: MouseEvent | KeyboardEvent) => unknown): this {
    this.clickCb = callback;
    return this;
  }
}

export class Menu {
  readonly dom: HTMLElement;
  private readonly items: MenuItem[] = [];
  private hideCb?: () => unknown;
  private readonly backdropHandler = (e: MouseEvent): void => {
    if (!this.dom.contains(e.target as Node)) this.hide();
  };

  constructor() {
    this.dom = document.createElement("div");
    this.dom.classList.add("menu");
  }

  setNoIcon(): this {
    this.dom.classList.add("mod-no-icon");
    return this;
  }
  setUseNativeMenu(useNativeMenu: boolean): this {
    void useNativeMenu; // Lattice always uses the DOM menu; the flag is accepted for parity.
    return this;
  }
  setParentElement(el: HTMLElement): this {
    void el; // Lattice mounts into activeDocument.body; accepted for parity.
    return this;
  }

  addItem(cb: (item: MenuItem) => unknown): this {
    const item = new MenuItem(() => this.hide());
    cb(item);
    this.items.push(item);
    this.dom.appendChild(item.dom);
    return this;
  }

  addSeparator(): this {
    const sep = document.createElement("div");
    sep.classList.add("menu-separator");
    this.dom.appendChild(sep);
    return this;
  }

  showAtMouseEvent(evt: MouseEvent): this {
    return this.showAtPosition({ x: evt.clientX, y: evt.clientY });
  }

  showAtPosition(position: MenuPositionDef, doc?: Document): this {
    const d = doc ?? (globalThis as { activeDocument?: Document }).activeDocument ?? document;
    this.dom.style.position = "fixed";
    this.dom.style.left = `${position.x}px`;
    this.dom.style.top = `${position.y}px`;
    d.body.appendChild(this.dom);
    // Defer backdrop binding so the opening click does not immediately close the menu.
    setTimeout(() => d.addEventListener("click", this.backdropHandler as EventListener, { capture: true }), 0);
    return this;
  }

  hide(): this {
    const d = this.dom.ownerDocument;
    d.removeEventListener("click", this.backdropHandler as EventListener, { capture: true });
    this.dom.remove();
    this.hideCb?.();
    return this;
  }

  close(): void {
    this.hide();
  }

  onHide(callback: () => unknown): void {
    this.hideCb = callback;
  }

  onHistoryBack(): void {
    this.hide();
  }

  static forEvent(evt: PointerEvent | MouseEvent): Menu {
    const menu = new Menu();
    menu.showAtMouseEvent(evt as MouseEvent);
    return menu;
  }
}

register("Menu", Menu);
register("MenuItem", MenuItem);
