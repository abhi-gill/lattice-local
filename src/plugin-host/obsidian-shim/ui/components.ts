// Obsidian component family (PLGN-05): the Button / ExtraButton / Text(+Area/Search) / Toggle /
// Dropdown / Slider / Color / MomentFormat / ProgressBar controls that `Setting.add*` build. Every
// control is DOM-built (createElement/textContent — never an HTML-string sink, L-09/D-01) and styled through
// the authored `.setting-item`-family classes (see ui.css / obsidian-vars.css aliases, T-05-11-3).
import type { HSL, IconName, RGB, TooltipOptions } from "obsidian";
import { register } from "../index";
import { setIcon } from "./icons";

/** Set a tooltip on an element without an HTML sink (aria-label + data-tooltip, Obsidian parity). */
function tooltip(el: HTMLElement, text: string): void {
  el.setAttribute("aria-label", text);
  el.setAttribute("data-tooltip", text);
}

export abstract class BaseComponent {
  disabled = false;

  /** Facilitates chaining. */
  then(cb: (component: this) => unknown): this {
    cb(this);
    return this;
  }

  setDisabled(disabled: boolean): this {
    this.disabled = disabled;
    return this;
  }
}

export abstract class ValueComponent<T> extends BaseComponent {
  registerOptionListener(listeners: Record<string, (value?: T) => T>, key: string): this {
    listeners[key] = (value?: T): T => {
      if (value !== undefined) this.setValue(value);
      return this.getValue();
    };
    return this;
  }

  abstract getValue(): T;
  abstract setValue(value: T): this;
}

export class ButtonComponent extends BaseComponent {
  readonly buttonEl: HTMLButtonElement;

  constructor(containerEl: HTMLElement) {
    super();
    this.buttonEl = document.createElement("button");
    this.buttonEl.classList.add("clickable-icon-none");
    containerEl.appendChild(this.buttonEl);
  }

  override setDisabled(disabled: boolean): this {
    this.disabled = disabled;
    this.buttonEl.disabled = disabled;
    return this;
  }

  setCta(): this {
    this.buttonEl.classList.add("mod-cta");
    return this;
  }
  removeCta(): this {
    this.buttonEl.classList.remove("mod-cta");
    return this;
  }
  setWarning(): this {
    this.buttonEl.classList.add("mod-warning");
    return this;
  }
  setDestructive(): this {
    this.buttonEl.classList.add("mod-destructive");
    return this;
  }
  removeDestructive(): this {
    this.buttonEl.classList.remove("mod-destructive");
    return this;
  }
  setTooltip(text: string, options?: TooltipOptions): this {
    void options;
    tooltip(this.buttonEl, text);
    return this;
  }
  setButtonText(name: string): this {
    this.buttonEl.textContent = name;
    return this;
  }
  setIcon(icon: IconName): this {
    setIcon(this.buttonEl, icon);
    return this;
  }
  setClass(cls: string): this {
    this.buttonEl.classList.add(cls);
    return this;
  }
  onClick(callback: (evt: MouseEvent) => unknown): this {
    this.buttonEl.addEventListener("click", (e) => void callback(e));
    return this;
  }
}

export class ExtraButtonComponent extends BaseComponent {
  readonly extraSettingsEl: HTMLElement;

  constructor(containerEl: HTMLElement) {
    super();
    this.extraSettingsEl = document.createElement("div");
    this.extraSettingsEl.classList.add("clickable-icon", "extra-setting-button");
    this.extraSettingsEl.setAttribute("role", "button");
    this.extraSettingsEl.tabIndex = 0;
    containerEl.appendChild(this.extraSettingsEl);
  }

  override setDisabled(disabled: boolean): this {
    this.disabled = disabled;
    this.extraSettingsEl.toggleAttribute("disabled", disabled);
    return this;
  }
  setTooltip(text: string, options?: TooltipOptions): this {
    void options;
    tooltip(this.extraSettingsEl, text);
    return this;
  }
  setIcon(icon: IconName): this {
    setIcon(this.extraSettingsEl, icon);
    return this;
  }
  onClick(callback: () => unknown): this {
    this.extraSettingsEl.addEventListener("click", () => void callback());
    return this;
  }
}

export abstract class AbstractTextComponent<T extends HTMLInputElement | HTMLTextAreaElement> extends ValueComponent<string> {
  readonly inputEl: T;
  private changeCb?: (value: string) => unknown;

  constructor(inputEl: T) {
    super();
    this.inputEl = inputEl;
    this.inputEl.addEventListener("input", () => this.onChanged());
  }

  override setDisabled(disabled: boolean): this {
    this.disabled = disabled;
    this.inputEl.disabled = disabled;
    return this;
  }
  getValue(): string {
    return this.inputEl.value;
  }
  setValue(value: string): this {
    this.inputEl.value = value;
    return this;
  }
  setPlaceholder(placeholder: string): this {
    this.inputEl.placeholder = placeholder;
    return this;
  }
  onChanged(): void {
    this.changeCb?.(this.inputEl.value);
  }
  onChange(callback: (value: string) => unknown): this {
    this.changeCb = callback;
    return this;
  }
}

export class TextComponent extends AbstractTextComponent<HTMLInputElement> {
  constructor(containerEl: HTMLElement) {
    const input = document.createElement("input");
    input.type = "text";
    containerEl.appendChild(input);
    super(input);
  }
}

export class TextAreaComponent extends AbstractTextComponent<HTMLTextAreaElement> {
  constructor(containerEl: HTMLElement) {
    const area = document.createElement("textarea");
    containerEl.appendChild(area);
    super(area);
  }
}

export class SearchComponent extends AbstractTextComponent<HTMLInputElement> {
  readonly clearButtonEl: HTMLElement;

  constructor(containerEl: HTMLElement) {
    const wrap = document.createElement("div");
    wrap.classList.add("search-input-container");
    const input = document.createElement("input");
    input.type = "search";
    wrap.appendChild(input);
    containerEl.appendChild(wrap);
    super(input);
    this.clearButtonEl = document.createElement("div");
    this.clearButtonEl.classList.add("search-input-clear-button");
    this.clearButtonEl.addEventListener("click", () => {
      this.setValue("");
      this.onChanged();
    });
    wrap.appendChild(this.clearButtonEl);
  }
}

export class MomentFormatComponent extends TextComponent {
  sampleEl: HTMLElement | null = null;
  private defaultFormat = "";

  setDefaultFormat(defaultFormat: string): this {
    this.defaultFormat = defaultFormat;
    this.inputEl.placeholder = defaultFormat;
    return this;
  }
  setSampleEl(sampleEl: HTMLElement): this {
    this.sampleEl = sampleEl;
    return this;
  }
  override setValue(value: string): this {
    super.setValue(value);
    this.updateSample();
    return this;
  }
  override onChanged(): void {
    super.onChanged();
    this.updateSample();
  }
  updateSample(): void {
    // The live date preview needs moment (lazy); the raw format string is a safe honest fallback.
    if (this.sampleEl) this.sampleEl.textContent = this.getValue() || this.defaultFormat;
  }
}

export class ToggleComponent extends ValueComponent<boolean> {
  readonly toggleEl: HTMLElement;
  private value = false;
  private changeCb?: (value: boolean) => unknown;

  constructor(containerEl: HTMLElement) {
    super();
    this.toggleEl = document.createElement("div");
    this.toggleEl.classList.add("checkbox-container");
    this.toggleEl.setAttribute("role", "switch");
    this.toggleEl.tabIndex = 0;
    this.toggleEl.addEventListener("click", () => this.onClick());
    containerEl.appendChild(this.toggleEl);
  }

  override setDisabled(disabled: boolean): this {
    this.disabled = disabled;
    this.toggleEl.toggleAttribute("disabled", disabled);
    return this;
  }
  getValue(): boolean {
    return this.value;
  }
  setValue(on: boolean): this {
    this.value = on;
    this.toggleEl.classList.toggle("is-enabled", on);
    this.toggleEl.setAttribute("aria-checked", String(on));
    return this;
  }
  setTooltip(text: string, options?: TooltipOptions): this {
    void options;
    tooltip(this.toggleEl, text);
    return this;
  }
  onClick(): void {
    if (this.disabled) return;
    this.setValue(!this.value);
    this.changeCb?.(this.value);
  }
  onChange(callback: (value: boolean) => unknown): this {
    this.changeCb = callback;
    return this;
  }
}

export class DropdownComponent extends ValueComponent<string> {
  readonly selectEl: HTMLSelectElement;
  private changeCb?: (value: string) => unknown;

  constructor(containerEl: HTMLElement) {
    super();
    this.selectEl = document.createElement("select");
    this.selectEl.classList.add("dropdown");
    this.selectEl.addEventListener("change", () => this.changeCb?.(this.selectEl.value));
    containerEl.appendChild(this.selectEl);
  }

  override setDisabled(disabled: boolean): this {
    this.disabled = disabled;
    this.selectEl.disabled = disabled;
    return this;
  }
  addOption(value: string, display: string): this {
    const opt = document.createElement("option");
    opt.value = value;
    opt.textContent = display;
    this.selectEl.appendChild(opt);
    return this;
  }
  addOptions(options: Record<string, string>): this {
    for (const [value, display] of Object.entries(options)) this.addOption(value, display);
    return this;
  }
  getValue(): string {
    return this.selectEl.value;
  }
  setValue(value: string): this {
    this.selectEl.value = value;
    return this;
  }
  onChange(callback: (value: string) => unknown): this {
    this.changeCb = callback;
    return this;
  }
}

export class SliderComponent extends ValueComponent<number> {
  readonly sliderEl: HTMLInputElement;
  private changeCb?: (value: number) => unknown;
  private instant = false;
  private displayFormat?: (value: number) => string;

  constructor(containerEl: HTMLElement) {
    super();
    this.sliderEl = document.createElement("input");
    this.sliderEl.type = "range";
    this.sliderEl.classList.add("slider");
    const fire = (): void => {
      this.changeCb?.(this.getValue());
    };
    this.sliderEl.addEventListener("input", () => {
      if (this.instant) fire();
    });
    this.sliderEl.addEventListener("change", fire);
    containerEl.appendChild(this.sliderEl);
  }

  override setDisabled(disabled: boolean): this {
    this.disabled = disabled;
    this.sliderEl.disabled = disabled;
    return this;
  }
  setInstant(instant: boolean): this {
    this.instant = instant;
    return this;
  }
  setLimits(min: number | null, max: number | null, step: number | "any"): this {
    if (min !== null) this.sliderEl.min = String(min);
    if (max !== null) this.sliderEl.max = String(max);
    this.sliderEl.step = String(step);
    return this;
  }
  getValue(): number {
    return Number(this.sliderEl.value);
  }
  setValue(value: number): this {
    this.sliderEl.value = String(value);
    return this;
  }
  getValuePretty(): string {
    return this.displayFormat ? this.displayFormat(this.getValue()) : String(this.getValue());
  }
  setDisplayFormat(format: (value: number) => string): this {
    this.displayFormat = format;
    return this;
  }
  setDynamicTooltip(): this {
    return this;
  }
  onChange(callback: (value: number) => unknown): this {
    this.changeCb = callback;
    return this;
  }
}

export class ColorComponent extends ValueComponent<string> {
  private readonly inputEl: HTMLInputElement;
  private changeCb?: (value: string) => unknown;

  constructor(containerEl: HTMLElement) {
    super();
    this.inputEl = document.createElement("input");
    this.inputEl.type = "color";
    this.inputEl.addEventListener("change", () => this.changeCb?.(this.inputEl.value));
    containerEl.appendChild(this.inputEl);
  }

  override setDisabled(disabled: boolean): this {
    this.disabled = disabled;
    this.inputEl.disabled = disabled;
    return this;
  }
  getValue(): string {
    return this.inputEl.value;
  }
  getValueRgb(): RGB {
    const v = this.inputEl.value.replace("#", "");
    return { r: parseInt(v.slice(0, 2), 16) || 0, g: parseInt(v.slice(2, 4), 16) || 0, b: parseInt(v.slice(4, 6), 16) || 0 };
  }
  getValueHsl(): HSL {
    const { r, g, b } = this.getValueRgb();
    return rgbToHsl(r, g, b);
  }
  setValue(value: string): this {
    this.inputEl.value = value;
    return this;
  }
  setValueRgb(rgb: RGB): this {
    return this.setValue(`#${[rgb.r, rgb.g, rgb.b].map((n) => Math.max(0, Math.min(255, n)).toString(16).padStart(2, "0")).join("")}`);
  }
  setValueHsl(hsl: HSL): this {
    const { r, g, b } = hslToRgb(hsl.h, hsl.s, hsl.l);
    return this.setValueRgb({ r, g, b });
  }
  onChange(callback: (value: string) => unknown): this {
    this.changeCb = callback;
    return this;
  }
}

export class ProgressBarComponent extends ValueComponent<number> {
  private value = 0;
  private readonly barEl: HTMLElement;

  constructor(containerEl: HTMLElement) {
    super();
    const wrap = document.createElement("div");
    wrap.classList.add("setting-progress-bar");
    this.barEl = document.createElement("div");
    this.barEl.classList.add("setting-progress-bar-inner");
    wrap.appendChild(this.barEl);
    containerEl.appendChild(wrap);
  }

  getValue(): number {
    return this.value;
  }
  setValue(value: number): this {
    this.value = Math.max(0, Math.min(100, value));
    this.barEl.style.width = `${this.value}%`;
    return this;
  }
}

function rgbToHsl(r: number, g: number, b: number): HSL {
  const rn = r / 255;
  const gn = g / 255;
  const bn = b / 255;
  const max = Math.max(rn, gn, bn);
  const min = Math.min(rn, gn, bn);
  const l = (max + min) / 2;
  let h = 0;
  let s = 0;
  if (max !== min) {
    const d = max - min;
    s = l > 0.5 ? d / (2 - max - min) : d / (max + min);
    if (max === rn) h = (gn - bn) / d + (gn < bn ? 6 : 0);
    else if (max === gn) h = (bn - rn) / d + 2;
    else h = (rn - gn) / d + 4;
    h /= 6;
  }
  return { h, s, l };
}

function hslToRgb(h: number, s: number, l: number): RGB {
  if (s === 0) {
    const v = Math.round(l * 255);
    return { r: v, g: v, b: v };
  }
  const hue = (t: number): number => {
    let tn = t;
    if (tn < 0) tn += 1;
    if (tn > 1) tn -= 1;
    if (tn < 1 / 6) return p + (q - p) * 6 * tn;
    if (tn < 1 / 2) return q;
    if (tn < 2 / 3) return p + (q - p) * (2 / 3 - tn) * 6;
    return p;
  };
  const q = l < 0.5 ? l * (1 + s) : l + s - l * s;
  const p = 2 * l - q;
  return {
    r: Math.round(hue(h + 1 / 3) * 255),
    g: Math.round(hue(h) * 255),
    b: Math.round(hue(h - 1 / 3) * 255),
  };
}

register("BaseComponent", BaseComponent);
register("ValueComponent", ValueComponent);
register("AbstractTextComponent", AbstractTextComponent);
register("ButtonComponent", ButtonComponent);
register("ExtraButtonComponent", ExtraButtonComponent);
register("TextComponent", TextComponent);
register("TextAreaComponent", TextAreaComponent);
register("SearchComponent", SearchComponent);
register("MomentFormatComponent", MomentFormatComponent);
register("ToggleComponent", ToggleComponent);
register("DropdownComponent", DropdownComponent);
register("SliderComponent", SliderComponent);
register("ColorComponent", ColorComponent);
register("ProgressBarComponent", ProgressBarComponent);
