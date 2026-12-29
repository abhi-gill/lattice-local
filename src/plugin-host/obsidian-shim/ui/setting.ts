// Setting + SettingTab + PluginSettingTab (PLGN-05). `new Setting(containerEl)` is the row builder
// every plugin settings page uses (data-files-editor x12, obsidian-git, icon-folder). Each row is
// DOM-built (createElement/textContent, never an HTML-string sink; L-09/D-01) and styled by the authored
// `.setting-item` family (ui.css). `add*` instantiate the component family (./components) into the
// control column. `PluginSettingTab` is the base plugins `extends` for their settings tab.
import type { App, Plugin, TooltipOptions } from "obsidian";
import { register } from "../index";
import {
  type BaseComponent,
  ButtonComponent,
  ColorComponent,
  DropdownComponent,
  ExtraButtonComponent,
  MomentFormatComponent,
  ProgressBarComponent,
  SearchComponent,
  SliderComponent,
  TextAreaComponent,
  TextComponent,
  ToggleComponent,
} from "./components";

function setNameOrFrag(el: HTMLElement, value: string | DocumentFragment): void {
  while (el.firstChild) el.removeChild(el.firstChild);
  if (typeof value === "string") el.textContent = value;
  else el.appendChild(value);
}

export class Setting {
  readonly settingEl: HTMLElement;
  readonly infoEl: HTMLElement;
  readonly nameEl: HTMLElement;
  readonly descEl: HTMLElement;
  readonly controlEl: HTMLElement;
  readonly components: BaseComponent[] = [];
  errorEl: HTMLElement | null = null;

  constructor(containerEl: HTMLElement) {
    this.settingEl = document.createElement("div");
    this.settingEl.classList.add("setting-item");

    this.infoEl = document.createElement("div");
    this.infoEl.classList.add("setting-item-info");
    this.nameEl = document.createElement("div");
    this.nameEl.classList.add("setting-item-name");
    this.descEl = document.createElement("div");
    this.descEl.classList.add("setting-item-description");
    this.infoEl.appendChild(this.nameEl);
    this.infoEl.appendChild(this.descEl);

    this.controlEl = document.createElement("div");
    this.controlEl.classList.add("setting-item-control");

    this.settingEl.appendChild(this.infoEl);
    this.settingEl.appendChild(this.controlEl);
    containerEl.appendChild(this.settingEl);
  }

  setName(name: string | DocumentFragment): this {
    setNameOrFrag(this.nameEl, name);
    return this;
  }
  setDesc(desc: string | DocumentFragment): this {
    setNameOrFrag(this.descEl, desc);
    return this;
  }
  setClass(cls: string): this {
    this.settingEl.classList.add(cls);
    return this;
  }
  setTooltip(tooltip: string, options?: TooltipOptions): this {
    void options;
    this.settingEl.setAttribute("aria-label", tooltip);
    this.settingEl.setAttribute("data-tooltip", tooltip);
    return this;
  }
  setHeading(): this {
    this.settingEl.classList.add("setting-item-heading");
    return this;
  }
  setDisabled(disabled: boolean): this {
    this.settingEl.classList.toggle("is-disabled", disabled);
    return this;
  }
  setErrorMessage(message: string | null): this {
    if (!message) {
      this.errorEl?.remove();
      this.errorEl = null;
      this.settingEl.classList.remove("is-invalid");
      return this;
    }
    if (!this.errorEl) {
      this.errorEl = document.createElement("div");
      this.errorEl.classList.add("setting-item-error");
      this.infoEl.appendChild(this.errorEl);
    }
    this.errorEl.textContent = message;
    this.settingEl.classList.add("is-invalid");
    return this;
  }

  private add<T extends BaseComponent>(component: T, cb: (c: T) => unknown): this {
    this.components.push(component);
    cb(component);
    return this;
  }

  addButton(cb: (component: ButtonComponent) => unknown): this {
    return this.add(new ButtonComponent(this.controlEl), cb);
  }
  addExtraButton(cb: (component: ExtraButtonComponent) => unknown): this {
    return this.add(new ExtraButtonComponent(this.controlEl), cb);
  }
  addToggle(cb: (component: ToggleComponent) => unknown): this {
    return this.add(new ToggleComponent(this.controlEl), cb);
  }
  addText(cb: (component: TextComponent) => unknown): this {
    return this.add(new TextComponent(this.controlEl), cb);
  }
  addTextArea(cb: (component: TextAreaComponent) => unknown): this {
    return this.add(new TextAreaComponent(this.controlEl), cb);
  }
  addSearch(cb: (component: SearchComponent) => unknown): this {
    return this.add(new SearchComponent(this.controlEl), cb);
  }
  addMomentFormat(cb: (component: MomentFormatComponent) => unknown): this {
    return this.add(new MomentFormatComponent(this.controlEl), cb);
  }
  addDropdown(cb: (component: DropdownComponent) => unknown): this {
    return this.add(new DropdownComponent(this.controlEl), cb);
  }
  addColorPicker(cb: (component: ColorComponent) => unknown): this {
    return this.add(new ColorComponent(this.controlEl), cb);
  }
  addProgressBar(cb: (component: ProgressBarComponent) => unknown): this {
    return this.add(new ProgressBarComponent(this.controlEl), cb);
  }
  addSlider(cb: (component: SliderComponent) => unknown): this {
    return this.add(new SliderComponent(this.controlEl), cb);
  }
  addComponent<T extends BaseComponent>(cb: (el: HTMLElement) => T): this {
    const component = cb(this.controlEl);
    this.components.push(component);
    return this;
  }

  then(cb: (setting: this) => unknown): this {
    cb(this);
    return this;
  }

  clear(): this {
    while (this.controlEl.firstChild) this.controlEl.removeChild(this.controlEl.firstChild);
    this.components.length = 0;
    return this;
  }
}

export abstract class SettingTab {
  readonly app: App;
  readonly containerEl: HTMLElement;
  icon = "";

  constructor(app: App) {
    this.app = app;
    this.containerEl = document.createElement("div");
    this.containerEl.classList.add("vertical-tab-content");
  }

  /** Override to render the tab. Default no-op (Obsidian parity). */
  display(): void {}

  /** Called when the tab is hidden; Lattice empties the container so re-display() starts clean. */
  hide(): void {
    while (this.containerEl.firstChild) this.containerEl.removeChild(this.containerEl.firstChild);
  }
}

export abstract class PluginSettingTab extends SettingTab {
  readonly plugin: Plugin;

  constructor(app: App, plugin: Plugin) {
    super(app);
    this.plugin = plugin;
  }
}

register("Setting", Setting);
register("SettingTab", SettingTab);
register("PluginSettingTab", PluginSettingTab);
