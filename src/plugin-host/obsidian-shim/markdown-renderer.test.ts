// MarkdownRenderer (read-only CM6 reading view) + misc utilities (Task 2, PLGN-05, D-13).
// jsdom environment. Proves: markdown renders via a CM6 reading-mode view (NOT an HTML pipeline),
// Platform reports the D-13 flags, requireApiVersion tracks 1.14.4, and moment stays lazy.
import { beforeAll, describe, expect, it } from "vitest";
import { Component } from "./component";
import { installGlobals } from "./globals";
import { isRegistered } from "./index";
import { MarkdownRenderer } from "./markdown-renderer";
import {
  apiVersion,
  debounce,
  getLanguage,
  htmlToMarkdown,
  isMomentLoaded,
  loadMoment,
  normalizePath,
  Platform,
  prepareFuzzySearch,
  parseYaml,
  requireApiVersion,
  setTooltip,
  stringifyYaml,
} from "./misc";
import { UnsupportedApiError } from "./unsupported";

import type { App } from "obsidian";

const fakeApp = {} as App;

beforeAll(() => {
  installGlobals();
});

describe("MarkdownRenderer — read-only CM6 reading view", () => {
  it("render mounts a CM6 reading-mode view (not an HTML pipeline) into the target element", async () => {
    const el = document.createElement("div");
    const component = new Component();
    await MarkdownRenderer.render(fakeApp, "# Hello\n\nworld body", el, "note.md", component);

    // It is a CodeMirror view, not a rendered HTML subtree.
    expect(el.querySelector(".cm-editor")).not.toBeNull();
    const content = el.querySelector(".cm-content");
    expect(content).not.toBeNull();
    // A markdown heading must NOT become a real <h1> element — that would mean an HTML pipeline.
    expect(el.querySelector("h1")).toBeNull();
    // Reading view = non-editable (markersAlwaysHidden + readOnly, Phase 1 L-04).
    expect(content?.getAttribute("contenteditable")).toBe("false");
    // The source text is present as editor content.
    expect(el.textContent).toContain("Hello");
    expect(el.textContent).toContain("world body");
  });

  it("render ties teardown to the component (unload destroys the view)", async () => {
    const el = document.createElement("div");
    const component = new Component();
    component.load();
    await MarkdownRenderer.render(fakeApp, "text", el, "note.md", component);
    expect(el.querySelector(".cm-editor")).not.toBeNull();
    component.unload();
    expect(el.querySelector(".cm-editor")).toBeNull();
  });

  it("static renderMarkdown is the deprecated alias and also mounts a reading view", async () => {
    const el = document.createElement("div");
    await MarkdownRenderer.renderMarkdown("plain", el, "n.md", new Component());
    expect(el.querySelector(".cm-editor")).not.toBeNull();
  });

  it("is registered into the obsidian module registry", () => {
    expect(isRegistered("MarkdownRenderer")).toBe(true);
  });
});

describe("Platform (D-13)", () => {
  it("reports a desktop app, never mobile", () => {
    expect(Platform.isDesktopApp).toBe(true);
    expect(Platform.isDesktop).toBe(true);
    expect(Platform.isMobile).toBe(false);
    expect(Platform.isMobileApp).toBe(false);
    expect(Platform.isIosApp).toBe(false);
    expect(Platform.isAndroidApp).toBe(false);
  });

  it("reports exactly one of macOS/Windows/Linux and a resource path prefix", () => {
    const osFlags = [Platform.isMacOS, Platform.isWin, Platform.isLinux].filter(Boolean);
    expect(osFlags.length).toBe(1);
    expect(typeof Platform.resourcePathPrefix).toBe("string");
  });

  it("is registered", () => {
    expect(isRegistered("Platform")).toBe(true);
  });
});

describe("requireApiVersion / apiVersion", () => {
  it("compares against 1.14.4", () => {
    expect(apiVersion).toBe("1.14.4");
    expect(requireApiVersion("1.7.2")).toBe(true);
    expect(requireApiVersion("1.14.4")).toBe(true);
    expect(requireApiVersion("1.13.0")).toBe(true);
    expect(requireApiVersion("2.0.0")).toBe(false);
    expect(requireApiVersion("1.15.0")).toBe(false);
  });
});

describe("moment — lazy, not in the initial import graph", () => {
  it("is NOT loaded until first touched", () => {
    expect(isMomentLoaded()).toBe(false);
  });

  it("loadMoment() dynamically imports it and exposes a working moment()", async () => {
    const m = (await loadMoment()) as (...a: unknown[]) => { format(f: string): string };
    expect(typeof m).toBe("function");
    expect(typeof m().format).toBe("function");
    expect(isMomentLoaded()).toBe(true);
    expect(isRegistered("moment")).toBe(true);
  });
});

describe("misc utilities", () => {
  it("normalizePath uses forward slashes and trims", () => {
    expect(normalizePath("/foo//bar/")).toBe("foo/bar");
    expect(normalizePath("foo\\bar")).toBe("foo/bar");
    expect(normalizePath("foo bar")).toBe("foo bar");
  });

  it("debounce coalesces rapid calls into one trailing invocation", async () => {
    let n = 0;
    const d = debounce(() => {
      n++;
    }, 10);
    d();
    d();
    d();
    await new Promise((r) => setTimeout(r, 40));
    expect(n).toBe(1);
    expect(typeof d.cancel).toBe("function");
  });

  it("setTooltip sets an accessible label without an HTML sink", () => {
    const el = document.createElement("div");
    setTooltip(el, "Click me");
    expect(el.getAttribute("aria-label")).toBe("Click me");
  });

  it("prepareFuzzySearch reuses fuzzysort ranking", () => {
    const search = prepareFuzzySearch("ban");
    const hit = search("banana");
    expect(hit).not.toBeNull();
    expect(typeof hit?.score).toBe("number");
    expect(Array.isArray(hit?.matches)).toBe(true);
    expect(search("xyzxyz")).toBeNull();
  });

  it("empty query matches everything with score 0", () => {
    const search = prepareFuzzySearch("");
    expect(search("anything")).toEqual({ score: 0, matches: [] });
  });

  it("parseYaml / stringifyYaml round-trip through the yaml engine", () => {
    expect(parseYaml("a: 1\nb: two")).toEqual({ a: 1, b: "two" });
    expect(stringifyYaml({ a: 1 })).toContain("a: 1");
  });

  it("getLanguage returns a language string", () => {
    expect(typeof getLanguage()).toBe("string");
  });

  it("htmlToMarkdown is a loud-unsupported stub", () => {
    expect(() => htmlToMarkdown("<p>hi</p>")).toThrow(UnsupportedApiError);
  });
});
