// Obsidian DOM / Array / window globals the plugins assume exist (05-RESEARCH "Obsidian globals
// plugins rely on"; PLGN-05). Obsidian augments the host prototypes with a pile of convenience
// helpers (`el.createDiv(...)` is used ~270 times by project-manager alone) and exposes
// `activeDocument`/`activeWindow`; unmodified plugin code calls these at module scope, so the shim
// must install them before any plugin loads.
//
// EVERY element here is built with `document.createElement` / `textContent` only — never an HTML
// string sink (the L-09 HTML-sink ban governs OUR shim code, D-01).
// `installGlobals()` is idempotent: it is called once at host init and is safe to call again.

const INSTALLED = Symbol.for("lattice.obsidian-globals.installed");

const SVG_NS = "http://www.w3.org/2000/svg";

/** Obsidian's createEl options; a bare string means "the class name" (Obsidian parity). */
interface ElInfo {
  cls?: string | string[];
  text?: string | DocumentFragment;
  attr?: Record<string, string | number | boolean | null>;
  title?: string;
  parent?: Node;
  value?: string;
  type?: string;
  prepend?: boolean;
  placeholder?: string;
  href?: string;
}

type AnyInfo = ElInfo | string | undefined;

/** Define a non-enumerable, idempotent prototype/global method (non-enumerable is REQUIRED on Array
 *  so `first`/`last` never leak into for-in / object spread). */
function define(target: object, name: string, value: unknown): void {
  const holder = target as unknown as Record<string, unknown>;
  if (Object.prototype.hasOwnProperty.call(holder, name)) return;
  Object.defineProperty(target, name, { value, writable: true, configurable: true, enumerable: false });
}

function classString(cls: string | string[] | undefined): string | null {
  if (cls === undefined) return null;
  return Array.isArray(cls) ? cls.join(" ") : cls;
}

/** Apply an Obsidian createEl options object to a freshly created element. */
function applyInfo(el: Element, info: AnyInfo): void {
  if (info === undefined) return;
  if (typeof info === "string") {
    el.setAttribute("class", info); // setAttribute works for both HTML and SVG (SVG className is read-only)
    return;
  }
  const cls = classString(info.cls);
  if (cls !== null) el.setAttribute("class", cls);
  if (info.text !== undefined) {
    if (typeof info.text === "string") el.textContent = info.text;
    else el.appendChild(info.text);
  }
  if (info.attr) {
    for (const [key, raw] of Object.entries(info.attr)) {
      if (raw === null || raw === false) continue;
      el.setAttribute(key, raw === true ? "" : String(raw));
    }
  }
  if (info.title !== undefined) el.setAttribute("title", info.title);
  if (info.href !== undefined) el.setAttribute("href", info.href);
  const writable = el as unknown as Record<string, unknown>;
  if (info.value !== undefined) writable.value = info.value;
  if (info.type !== undefined) writable.type = info.type;
  if (info.placeholder !== undefined) writable.placeholder = info.placeholder;
}

/** Place a created element under its parent (own element unless `info.parent` overrides). */
function place(el: Element, parent: Node | null, info: AnyInfo): void {
  const target = (typeof info === "object" && info?.parent) || parent;
  if (!target) return;
  const prepend = typeof info === "object" && info?.prepend === true;
  if (prepend) (target as ParentNode).prepend(el);
  else target.appendChild(el);
}

function makeEl(tag: string, info: AnyInfo, parent: Node | null, callback?: (el: HTMLElement) => void): HTMLElement {
  const el = document.createElement(tag);
  applyInfo(el, info);
  place(el, parent, info);
  callback?.(el);
  return el;
}

function makeSvg(tag: string, info: AnyInfo, parent: Node | null, callback?: (el: SVGElement) => void): SVGElement {
  const el = document.createElementNS(SVG_NS, tag);
  applyInfo(el, info);
  place(el, parent, info);
  callback?.(el);
  return el;
}

/** Install the Element/HTMLElement/Node/Array/window globals. Idempotent (safe to call twice). */
export function installGlobals(): void {
  const g = globalThis as unknown as Record<PropertyKey, unknown>;
  if (g[INSTALLED]) return;

  const el = Element.prototype;
  const html = HTMLElement.prototype;
  const arr = Array.prototype;

  // ---- creation helpers (parent = the element the method is called on) ----
  define(el, "createEl", function (this: Element, tag: string, info?: AnyInfo, cb?: (e: HTMLElement) => void) {
    return makeEl(tag, info, this, cb);
  });
  define(el, "createDiv", function (this: Element, info?: AnyInfo, cb?: (e: HTMLElement) => void) {
    return makeEl("div", info, this, cb);
  });
  define(el, "createSpan", function (this: Element, info?: AnyInfo, cb?: (e: HTMLElement) => void) {
    return makeEl("span", info, this, cb);
  });
  define(el, "createSvg", function (this: Element, tag: string, info?: AnyInfo, cb?: (e: SVGElement) => void) {
    return makeSvg(tag, info, this, cb);
  });

  // ---- tree / query helpers ----
  define(el, "empty", function (this: Element) {
    while (this.firstChild) this.removeChild(this.firstChild);
  });
  define(el, "detach", function (this: Element) {
    this.parentNode?.removeChild(this);
  });
  define(el, "find", function (this: Element, selector: string) {
    return this.querySelector(selector);
  });
  define(el, "findAll", function (this: Element, selector: string) {
    return Array.from(this.querySelectorAll(selector));
  });

  // ---- class / text / attr helpers ----
  define(el, "addClass", function (this: Element, ...classes: string[]) {
    this.classList.add(...classes);
  });
  define(el, "removeClass", function (this: Element, ...classes: string[]) {
    this.classList.remove(...classes);
  });
  define(el, "toggleClass", function (this: Element, classes: string | string[], value: boolean) {
    for (const c of Array.isArray(classes) ? classes : [classes]) this.classList.toggle(c, value);
  });
  define(el, "setText", function (this: Element, val: string | DocumentFragment) {
    if (typeof val === "string") this.textContent = val;
    else {
      this.textContent = "";
      this.appendChild(val);
    }
  });
  define(el, "getText", function (this: Element) {
    return this.textContent ?? "";
  });
  define(el, "setAttr", function (this: Element, name: string, value: string | number | boolean | null) {
    if (value === null || value === false) this.removeAttribute(name);
    else this.setAttribute(name, value === true ? "" : String(value));
  });

  // ---- style helpers (HTMLElement.style) ----
  define(html, "setCssStyles", function (this: HTMLElement, styles: Partial<CSSStyleDeclaration>) {
    Object.assign(this.style, styles);
  });
  define(html, "setCssProps", function (this: HTMLElement, props: Record<string, string>) {
    for (const [k, v] of Object.entries(props)) this.style.setProperty(k, v);
  });
  define(html, "show", function (this: HTMLElement) {
    this.style.removeProperty("display");
  });
  define(html, "hide", function (this: HTMLElement) {
    this.style.display = "none";
  });

  // ---- Array.first / Array.last (NON-enumerable) ----
  define(arr, "first", function (this: unknown[]) {
    return this.length > 0 ? this[0] : undefined;
  });
  define(arr, "last", function (this: unknown[]) {
    return this.length > 0 ? this[this.length - 1] : undefined;
  });

  // ---- global create* + activeDocument/activeWindow ----
  define(g as object, "createEl", (tag: string, info?: AnyInfo, cb?: (e: HTMLElement) => void) => makeEl(tag, info, null, cb));
  define(g as object, "createDiv", (info?: AnyInfo, cb?: (e: HTMLElement) => void) => makeEl("div", info, null, cb));
  define(g as object, "createSpan", (info?: AnyInfo, cb?: (e: HTMLElement) => void) => makeEl("span", info, null, cb));
  define(g as object, "createSvg", (tag: string, info?: AnyInfo, cb?: (e: SVGElement) => void) => makeSvg(tag, info, null, cb));
  define(g as object, "createFragment", () => document.createDocumentFragment());

  // Single-window app: the active document/window are simply the host document/window (popout
  // windows are not a Lattice concept; plugins that read these still get a valid target).
  Object.defineProperty(g, "activeDocument", { get: () => document, configurable: true });
  Object.defineProperty(g, "activeWindow", { get: () => window, configurable: true });

  g[INSTALLED] = true;
}
