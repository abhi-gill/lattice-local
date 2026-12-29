// UI-class surface tests (Task 1, PLGN-05). Every class is DOM-built (createElement/textContent,
// never an HTML-string sink) and registered into the obsidian module registry (05-10). jsdom env.
import { readdirSync, readFileSync } from "node:fs";
import path from "node:path";
import type { App } from "obsidian";
import { beforeAll, describe, expect, it, vi } from "vitest";
import { installGlobals } from "../globals";
import { isRegistered } from "../index";
import { ButtonComponent, DropdownComponent, SliderComponent, ToggleComponent } from "./components";
import { getIcon, getIconIds, setIcon } from "./icons";
import { Menu } from "./menu";
import { Modal } from "./modal";
import { Notice } from "./notice";
import { Keymap, Scope } from "./scope";
import { PluginSettingTab, Setting } from "./setting";
import { FuzzySuggestModal, SuggestModal } from "./suggest";

// vitest runs with cwd = repo root; this is the ui/ source directory under test.
const here = "src/plugin-host/obsidian-shim/ui";

/** A minimal App stand-in; the UI classes only read app.keymap defensively. */
const fakeApp = { keymap: new Keymap() } as unknown as App;

beforeAll(() => {
  installGlobals();
});

describe("Setting + component family", () => {
  it("renders a .setting-item with a name and a working toggle change callback", () => {
    const root = document.createElement("div");
    const changed = vi.fn();
    const setting = new Setting(root).setName("Enable foo").setDesc("do the foo");
    setting.addToggle((t) => t.setValue(false).onChange(changed));

    const item = root.querySelector(".setting-item");
    expect(item).not.toBeNull();
    expect(setting.nameEl.textContent).toBe("Enable foo");
    expect(setting.descEl.textContent).toBe("do the foo");

    const toggle = setting.components[0] as ToggleComponent;
    expect(toggle).toBeInstanceOf(ToggleComponent);
    toggle.toggleEl.click();
    expect(changed).toHaveBeenCalledWith(true);
    expect(toggle.getValue()).toBe(true);
  });

  it("exposes the full add* component set", () => {
    const setting = new Setting(document.createElement("div"));
    for (const m of [
      "addButton",
      "addExtraButton",
      "addText",
      "addTextArea",
      "addSearch",
      "addToggle",
      "addDropdown",
      "addSlider",
      "addColorPicker",
      "addMomentFormat",
      "addProgressBar",
      "setHeading",
      "setName",
      "setDesc",
    ]) {
      expect(typeof (setting as unknown as Record<string, unknown>)[m]).toBe("function");
    }
  });

  it("addButton/addDropdown/addSlider build real controls and fire callbacks", () => {
    const root = document.createElement("div");
    const clicked = vi.fn();
    const picked = vi.fn();
    const slid = vi.fn();
    const setting = new Setting(root);
    setting.addButton((b) => b.setButtonText("Go").setCta().onClick(clicked));
    setting.addDropdown((d) => d.addOption("a", "Apple").addOption("b", "Banana").onChange(picked));
    setting.addSlider((s) => s.setLimits(0, 10, 1).setValue(5).onChange(slid));

    const btn = setting.components[0] as ButtonComponent;
    btn.buttonEl.click();
    expect(clicked).toHaveBeenCalled();

    const dd = setting.components[1] as DropdownComponent;
    dd.selectEl.value = "b";
    dd.selectEl.dispatchEvent(new Event("change"));
    expect(picked).toHaveBeenCalledWith("b");

    const sl = setting.components[2] as SliderComponent;
    expect(sl.getValue()).toBe(5);
  });

  it("setHeading marks the row as a heading", () => {
    const root = document.createElement("div");
    const s = new Setting(root).setName("Section").setHeading();
    expect(s.settingEl.classList.contains("setting-item-heading")).toBe(true);
  });
});

describe("PluginSettingTab", () => {
  it("is constructable with (app, plugin) and has display()/hide()", () => {
    class MyTab extends PluginSettingTab {
      display(): void {
        new Setting(this.containerEl).setName("hi");
      }
    }
    const plugin = { app: fakeApp } as unknown as ConstructorParameters<typeof PluginSettingTab>[1];
    const tab = new MyTab(fakeApp, plugin);
    tab.display();
    expect(tab.containerEl.querySelector(".setting-item")).not.toBeNull();
    tab.hide();
    expect(tab.containerEl.childElementCount).toBe(0);
  });
});

describe("Modal", () => {
  it("opens into activeDocument.body and closes cleanly", () => {
    const opened = vi.fn();
    const closed = vi.fn();
    class MyModal extends Modal {
      onOpen(): void {
        opened();
        this.contentEl.createEl("p", { text: "body" });
      }
      onClose(): void {
        closed();
      }
    }
    const m = new MyModal(fakeApp);
    m.setTitle("Title");
    m.open();
    expect(opened).toHaveBeenCalled();
    expect(document.body.querySelector(".modal-container")).not.toBeNull();
    expect(m.titleEl.textContent).toBe("Title");
    expect(m.contentEl.textContent).toContain("body");
    m.close();
    expect(closed).toHaveBeenCalled();
    expect(document.body.querySelector(".modal-container")).toBeNull();
  });
});

describe("Menu", () => {
  it("renders items and fires onClick", () => {
    const onClick = vi.fn();
    const menu = new Menu();
    menu.addItem((i) => i.setTitle("Rename").setIcon("pencil").onClick(onClick));
    menu.addSeparator();
    menu.addItem((i) => i.setTitle("Delete"));
    menu.showAtPosition({ x: 0, y: 0 });

    const items = document.body.querySelectorAll(".menu .menu-item");
    expect(items.length).toBe(2);
    (items[0] as HTMLElement).click();
    expect(onClick).toHaveBeenCalled();

    menu.hide();
    expect(document.body.querySelector(".menu")).toBeNull();
  });
});

describe("Notice", () => {
  it("shows a message element and hides on demand", () => {
    const n = new Notice("saved", 0);
    expect(n.messageEl.textContent).toBe("saved");
    expect(document.body.querySelector(".notice")).not.toBeNull();
    n.setMessage("updated");
    expect(n.messageEl.textContent).toBe("updated");
    n.hide();
    expect(document.body.contains(n.noticeEl)).toBe(false);
  });
});

describe("SuggestModal / FuzzySuggestModal", () => {
  it("FuzzySuggestModal fuzzy-filters its items", async () => {
    const chosen = vi.fn();
    class Picker extends FuzzySuggestModal<string> {
      getItems(): string[] {
        return ["apple", "banana", "cranberry"];
      }
      getItemText(item: string): string {
        return item;
      }
      onChooseItem(item: string): void {
        chosen(item);
      }
    }
    const p = new Picker(fakeApp);
    const results = await p.getSuggestions("ban");
    expect(results.length).toBeGreaterThan(0);
    expect(results[0].item).toBe("banana");

    const el = document.createElement("div");
    p.renderSuggestion(results[0], el);
    expect(el.textContent).toContain("banana");

    // choosing a fuzzy match routes to onChooseItem with the unwrapped item
    p.onChooseSuggestion(results[0], new MouseEvent("click"));
    expect(chosen).toHaveBeenCalledWith("banana");
  });

  it("SuggestModal is an abstract base that opens an input + result container", () => {
    class S extends SuggestModal<string> {
      getSuggestions(): string[] {
        return ["x"];
      }
      renderSuggestion(v: string, el: HTMLElement): void {
        el.textContent = v;
      }
      onChooseSuggestion(): void {}
    }
    const s = new S(fakeApp);
    s.open();
    expect(s.inputEl).toBeInstanceOf(HTMLInputElement);
    expect(s.resultContainerEl).not.toBeNull();
    s.close();
  });
});

describe("Scope / Keymap", () => {
  it("Scope.register returns a handler that unregister removes", () => {
    const scope = new Scope();
    const handler = scope.register(["Mod"], "k", () => false);
    expect(handler).toBeTruthy();
    scope.unregister(handler); // must not throw
  });

  it("Keymap.pushScope/popScope and isModifier", () => {
    const km = new Keymap();
    const scope = new Scope();
    km.pushScope(scope);
    km.popScope(scope);
    const evt = { ctrlKey: true, metaKey: false, altKey: false, shiftKey: false } as unknown as KeyboardEvent;
    expect(Keymap.isModifier(evt, "Ctrl")).toBe(true);
    expect(Keymap.isModifier(evt, "Alt")).toBe(false);
  });
});

describe("icons", () => {
  it("setIcon mounts an <svg> built via the SVG DOM (no HTML-string sink)", () => {
    const el = document.createElement("div");
    setIcon(el, "check");
    const svg = el.querySelector("svg");
    expect(svg).not.toBeNull();
    expect(svg?.namespaceURI).toBe("http://www.w3.org/2000/svg");
  });

  it("getIcon returns an SVG for a known id and null for an unknown id; getIconIds lists ids", () => {
    expect(getIcon("check")).toBeInstanceOf(SVGElement);
    expect(getIcon("definitely-not-an-icon-xyz")).toBeNull();
    const ids = getIconIds();
    expect(Array.isArray(ids)).toBe(true);
    expect(ids.length).toBeGreaterThan(0);
  });
});

describe("registry wiring", () => {
  it("registers every implemented UI class into the obsidian module registry", () => {
    for (const name of [
      "Notice",
      "Modal",
      "Menu",
      "Setting",
      "PluginSettingTab",
      "ButtonComponent",
      "ExtraButtonComponent",
      "TextComponent",
      "ToggleComponent",
      "DropdownComponent",
      "SliderComponent",
      "ColorComponent",
      "SuggestModal",
      "FuzzySuggestModal",
      "EditorSuggest",
      "Scope",
      "Keymap",
      "setIcon",
      "getIcon",
      "getIconIds",
    ]) {
      expect(isRegistered(name), `${name} must be registered`).toBe(true);
    }
  });
});

describe("L-09: no HTML-sink in the shim UI source", () => {
  it("no ui/*.ts file references an HTML-string sink property", () => {
    // Build the banned tokens by concatenation so this test file itself contains none of the
    // literal strings — keeping `grep -rc` over the ui/ dir at exactly zero (acceptance criterion).
    const H = "HTML";
    const sink = new RegExp(["inner" + H, "outer" + H, "insertAdjacent" + H].join("|"));
    const files = readdirSync(here, { withFileTypes: true })
      .map((e) => e.name)
      .filter((name) => name.endsWith(".ts"));
    expect(files.length).toBeGreaterThan(0);
    for (const name of files) {
      const src = readFileSync(path.join(here, name), "utf8");
      expect(sink.test(src), `${name} must not use an HTML sink`).toBe(false);
    }
  });
});
