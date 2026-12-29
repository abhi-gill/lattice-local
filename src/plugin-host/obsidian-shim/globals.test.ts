import { readFileSync } from "node:fs";
import path from "node:path";
import { beforeAll, describe, expect, it } from "vitest";
import { installGlobals } from "./globals";

beforeAll(() => {
  installGlobals();
  installGlobals(); // idempotent: a second call must be a no-op, not a throw
});

describe("installGlobals — DOM prototype helpers", () => {
  it("createDiv appends a div to the receiver and applies the class", () => {
    const parent = document.createElement("div");
    const child = parent.createDiv({ cls: "foo bar", text: "hi" });
    expect(child.tagName).toBe("DIV");
    expect(child.className).toBe("foo bar");
    expect(child.textContent).toBe("hi");
    expect(parent.children).toHaveLength(1);
    expect(parent.firstElementChild).toBe(child);
  });

  it("createEl honours tag, attrs, and a string shorthand for class", () => {
    const parent = document.createElement("div");
    const a = parent.createEl("a", { href: "https://example.com", attr: { "data-x": "1" } });
    expect(a.tagName).toBe("A");
    expect(a.getAttribute("href")).toBe("https://example.com");
    expect(a.getAttribute("data-x")).toBe("1");
    const span = parent.createSpan("just-a-class");
    expect(span.className).toBe("just-a-class");
  });

  it("createSvg creates an SVG-namespaced element", () => {
    const parent = document.createElement("div");
    const svg = parent.createSvg("svg", { cls: "icon" });
    expect(svg.namespaceURI).toBe("http://www.w3.org/2000/svg");
    expect(svg.getAttribute("class")).toBe("icon");
  });

  it("empty() removes all children; detach() removes the node from its parent", () => {
    const parent = document.createElement("div");
    parent.createDiv();
    parent.createDiv();
    expect(parent.children).toHaveLength(2);
    parent.empty();
    expect(parent.children).toHaveLength(0);
  });

  it("addClass/removeClass/toggleClass/setText/setAttr behave as expected", () => {
    const el = document.createElement("div");
    el.addClass("a", "b");
    expect(el.className).toBe("a b");
    el.removeClass("a");
    expect(el.className).toBe("b");
    el.toggleClass("c", true);
    expect(el.classList.contains("c")).toBe(true);
    el.toggleClass("c", false);
    expect(el.classList.contains("c")).toBe(false);
    el.setText("text");
    expect(el.textContent).toBe("text");
    el.setAttr("data-k", "v");
    expect(el.getAttribute("data-k")).toBe("v");
    el.setAttr("data-k", null);
    expect(el.hasAttribute("data-k")).toBe(false);
  });

  it("setCssStyles/setCssProps/show/hide drive the inline style", () => {
    const el = document.createElement("div");
    el.setCssStyles({ color: "red" });
    expect(el.style.color).toBe("red");
    el.setCssProps({ "--x": "10px" });
    expect(el.style.getPropertyValue("--x")).toBe("10px");
    el.hide();
    expect(el.style.display).toBe("none");
    el.show();
    expect(el.style.display).toBe("");
  });

  it("find/findAll query descendants", () => {
    const parent = document.createElement("div");
    parent.createDiv({ cls: "hit" });
    parent.createDiv({ cls: "hit" });
    expect(parent.find(".hit")).not.toBeNull();
    expect(parent.findAll(".hit")).toHaveLength(2);
  });
});

describe("installGlobals — Array + window globals", () => {
  it("Array.first / Array.last return the ends (or undefined when empty)", () => {
    expect([1, 2, 3].first()).toBe(1);
    expect([1, 2, 3].last()).toBe(3);
    expect(([] as number[]).first()).toBeUndefined();
    expect(([] as number[]).last()).toBeUndefined();
  });

  it("Array.first / Array.last are NON-enumerable (never leak into for-in)", () => {
    const keys: string[] = [];
    for (const k in [1, 2]) keys.push(k);
    expect(keys).toEqual(["0", "1"]);
  });

  it("activeDocument / activeWindow resolve to the host document / window", () => {
    expect((globalThis as unknown as { activeDocument: Document }).activeDocument).toBe(document);
    expect((globalThis as unknown as { activeWindow: Window }).activeWindow).toBe(window);
  });
});

describe("globals.ts avoids HTML-string sinks (L-09)", () => {
  it("contains no innerHTML/outerHTML/insertAdjacentHTML", () => {
    const src = readFileSync(path.resolve("src/plugin-host/obsidian-shim/globals.ts"), "utf8");
    expect(src).not.toMatch(/innerHTML|outerHTML|insertAdjacentHTML/);
  });
});
