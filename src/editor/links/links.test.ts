import { describe, it, expect, afterEach, vi } from "vitest";
import type { EditorView } from "@codemirror/view";
import { baseExtensions } from "../extensions";
import { markdownExtensions } from "../grammar";
import { livePreview } from "../live-preview";
import { decoSnapshot, makeView, selectAt, visibleText } from "../testing";
import { FakeBackend } from "../../model/testing-backend";
import { createServices } from "../../app/services";
import { createLinkActions, findSubpathLine, newNotePath, splitLinktext } from "../../app/link-commands";
import { MarkdownViewModel } from "../../app/Workspace";
import {
  linkActionsFacet,
  linkAt,
  linkFollow,
  onAuxClick,
  onClick,
  onMouseDown,
  decideFollow,
  type LinkActions,
} from "./follow";
import { linkDisplay, linkResolverFacet, refreshLinks, sourcePathFacet } from "./wikilink-display";

let view: EditorView | null = null;
afterEach(() => {
  view?.destroy();
  view = null;
});

function open(text: string, opts: { cursor?: number; resolved?: string[]; actions?: LinkActions; live?: boolean } = {}): EditorView {
  const resolved = new Set(opts.resolved ?? []);
  view = makeView(text, {
    selection: { anchor: opts.cursor ?? text.length },
    extensions: baseExtensions({
      markdownExtensions,
      extra: [
        ...(opts.live === false ? [] : [livePreview(), linkDisplay]),
        sourcePathFacet.of("src.md"),
        linkFollow,
        linkResolverFacet.of((lt) => ({ path: resolved.has(lt) ? `${lt}.md` : null })),
        ...(opts.actions ? [linkActionsFacet.of(opts.actions)] : []),
      ],
    }),
  });
  return view;
}
const classes = (v: EditorView) => decoSnapshot(v).filter((d) => d.cls).map((d) => `${d.cls}@${d.from}-${d.to}`);
const mouse = (type: string, init: MouseEventInit = {}) => new MouseEvent(type, { bubbles: true, cancelable: true, button: 0, ...init });

function stubActions() {
  const a = { openLink: vi.fn(), openExternal: vi.fn() };
  return a as LinkActions & typeof a;
}
/** jsdom has no layout: pin posAtCoords to a document position. */
function pointAt(v: EditorView, pos: number) {
  vi.spyOn(v, "posAtCoords").mockReturnValue(pos);
}

describe("wikilink display", () => {
  it("shows the alias only, with cm-wikilink, when inactive", () => {
    const v = open("[[Note|Alias]]\nz", { cursor: 16, resolved: ["Note"] });
    expect(visibleText(v)).toBe("Alias\nz");
    expect(classes(v).some((c) => c.startsWith("cm-wikilink@"))).toBe(true);
    expect(classes(v).some((c) => c.startsWith("cm-wikilink-unresolved"))).toBe(false);
  });
  it("[[Note#Heading]] shows the text between the brackets", () => {
    const v = open("[[Note#Heading]]\nz", { cursor: 18, resolved: ["Note"] });
    expect(visibleText(v)).toBe("Note#Heading\nz");
  });
  it("touched shows raw source", () => {
    const v = open("[[Note|Alias]]\nz", { cursor: 3, resolved: ["Note"] });
    expect(visibleText(v)).toBe("[[Note|Alias]]\nz");
  });
  it("unresolved links get cm-wikilink-unresolved on the shown text", () => {
    const v = open("[[Nope]] and [[Yes]]\nz", { cursor: 22, resolved: ["Yes"] });
    const un = classes(v).filter((c) => c.startsWith("cm-wikilink-unresolved"));
    expect(un).toEqual(["cm-wikilink-unresolved@2-6"]);
  });
  it("refreshLinks re-evaluates resolution", () => {
    const set = new Set<string>();
    view = makeView("[[A]]\nz", {
      selection: { anchor: 7 },
      extensions: baseExtensions({
        markdownExtensions,
        extra: [livePreview(), linkDisplay, linkResolverFacet.of((lt) => ({ path: set.has(lt) ? "x" : null }))],
      }),
    });
    expect(classes(view).some((c) => c.startsWith("cm-wikilink-unresolved"))).toBe(true);
    set.add("A");
    view.dispatch({ effects: refreshLinks.of(null) });
    expect(classes(view).some((c) => c.startsWith("cm-wikilink-unresolved"))).toBe(false);
  });
  it("![[x]] is a chip with an icon and never loads content; touched shows source", () => {
    const v = open("![[x]]\nz", { cursor: 8 });
    const chip = decoSnapshot(v).find((d) => d.widget === "EmbedChipWidget");
    expect(chip).toBeTruthy();
    expect(visibleText(v)).toBe("\nz");
    const el = v.dom.querySelector(".cm-embed-chip");
    expect(el?.textContent).toContain("x");
    expect(el?.querySelector(".cm-embed-chip-icon")).toBeTruthy();
    selectAt(v, 2);
    expect(decoSnapshot(v).some((d) => d.widget === "EmbedChipWidget")).toBe(false);
  });
});

describe("follow", () => {
  it("rendered wikilink: plain click opens it with the buffer's source path", () => {
    const a = stubActions();
    const v = open("[[Note#H]]\nz", { cursor: 12, actions: a });
    pointAt(v, 4);
    const down = mouse("mousedown");
    onMouseDown(down, v);
    selectAt(v, 4); // mousedown moves the cursor, revealing the source
    onClick(mouse("click"), v);
    expect(a.openLink).toHaveBeenCalledWith("Note#H", "src.md", false);
  });
  it("middle click and Cmd+Alt+click open in a new leaf", () => {
    const a = stubActions();
    const v = open("[[Note]]\nz", { cursor: 10, actions: a });
    pointAt(v, 4);
    onAuxClick(mouse("auxclick", { button: 1 }), v);
    onClick(mouse("click", { metaKey: true, altKey: true }), v);
    expect(a.openLink.mock.calls).toEqual([
      ["Note", "src.md", true],
      ["Note", "src.md", true],
    ]);
  });
  it("Cmd/Ctrl+click follows even when the link is active (source) and plain click does not", () => {
    const a = stubActions();
    const v = open("[[Note]]\nz", { cursor: 3, actions: a, live: false });
    pointAt(v, 4);
    onMouseDown(mouse("mousedown"), v);
    onClick(mouse("click"), v);
    expect(a.openLink).not.toHaveBeenCalled();
    onMouseDown(mouse("mousedown", { ctrlKey: true }), v);
    onClick(mouse("click", { ctrlKey: true }), v);
    expect(a.openLink).toHaveBeenCalledWith("Note", "src.md", false);
  });
  it("a click that ends with a text selection does not navigate", () => {
    const a = stubActions();
    const v = open("[[Note]] and more\nz", { cursor: 19, actions: a });
    pointAt(v, 4);
    onMouseDown(mouse("mousedown"), v);
    selectAt(v, 2, 12);
    onClick(mouse("click"), v);
    expect(a.openLink).not.toHaveBeenCalled();
  });
  it("embed chip click opens its target", () => {
    const a = stubActions();
    const v = open("![[pic.png]]\nz", { cursor: 14, actions: a });
    const chip = v.dom.querySelector(".cm-embed-chip") as HTMLElement;
    chip.dispatchEvent(mouse("mousedown"));
    // mousedown moves the cursor, which swaps the chip for source; the click then lands on the common ancestor.
    vi.spyOn(v, "posAtCoords").mockReturnValue(null);
    selectAt(v, 0);
    v.contentDOM.dispatchEvent(mouse("click"));
    expect(a.openLink).toHaveBeenCalledWith("pic.png", "src.md", false);
  });
  it("markdown links: http -> openExternal, relative -> openLink, other schemes ignored", () => {
    const a = stubActions();
    const text = "[a](https://example.com) [b](rel%20note.md) [c](file:///etc/passwd) [d](javascript:alert(1))\nz";
    const v = open(text, { cursor: text.length, actions: a });
    for (const pos of [3, 27, 45, 72]) {
      pointAt(v, pos);
      (v.posAtCoords as unknown as ReturnType<typeof vi.fn>).mockReturnValue(pos);
      onMouseDown(mouse("mousedown", { metaKey: true }), v);
      onClick(mouse("click", { metaKey: true }), v);
    }
    expect(a.openExternal.mock.calls).toEqual([["https://example.com"]]);
    expect(a.openLink.mock.calls).toEqual([["rel note.md", "src.md", false]]);
  });
  it("linkAt only matches inside the construct and decideFollow honours modifiers", () => {
    const v = open("see [[Note]] x\nz", { cursor: 16 });
    expect(linkAt(v.state, 0)).toBeNull();
    expect(linkAt(v.state, 6)?.kind).toBe("wikilink");
    const hit = linkAt(v.state, 6)!;
    const base = { button: 0, metaKey: false, ctrlKey: false, altKey: false };
    expect(decideFollow(v.state, hit, base, false).follow).toBe(false);
    expect(decideFollow(v.state, hit, base, true).follow).toBe(true);
    expect(decideFollow(v.state, hit, { ...base, metaKey: true }, false).follow).toBe(true);
    expect(decideFollow(v.state, hit, { ...base, button: 2 }, true).follow).toBe(false);
  });
});

describe("subpath scroll targets", () => {
  const text = "# Top\n\n## Sub Heading\ntext\n\npara one ^blk-1\n\n### Other\n";
  it("finds headings case-insensitively", () => {
    expect(findSubpathLine(text, "#sub heading")).toBe(2);
    expect(findSubpathLine(text, "#TOP")).toBe(0);
  });
  it("nested #A#B targets the last segment", () => {
    expect(findSubpathLine(text, "#Top#Other")).toBe(7);
  });
  it("finds block ids", () => {
    expect(findSubpathLine(text, "#^blk-1")).toBe(5);
    expect(findSubpathLine(text, "#^missing")).toBeNull();
    expect(findSubpathLine(text, "#Missing")).toBeNull();
  });
  it("splitLinktext separates alias and subpath", () => {
    expect(splitLinktext("Note#H|Alias")).toEqual({ linkpath: "Note", subpath: "#H" });
    expect(splitLinktext("#H")).toEqual({ linkpath: "", subpath: "#H" });
  });
});

async function world(files: Record<string, string>) {
  const backend = new FakeBackend(files);
  const services = createServices(backend);
  await services.vault.load();
  const external = vi.fn(async () => undefined);
  const actions = createLinkActions(services, external);
  return { backend, services, actions, external };
}

describe("openLink (workspace level)", () => {
  it("opens the resolved note", async () => {
    const w = await world({ "A.md": "[[B]]", "B.md": "b" });
    await w.actions.openLink("B", "A.md", false);
    expect(w.services.workspace.getActiveFile()?.path).toBe("B.md");
  });
  it("opens at #Heading with the cursor placed there", async () => {
    const w = await world({ "A.md": "x", "B.md": "# One\n\n## Two\nbody\n" });
    await w.actions.openLink("B#Two", "A.md", false);
    const m = w.services.workspace.activeLeaf?.view as MarkdownViewModel;
    expect(m.file.path).toBe("B.md");
    expect(m.pendingCursor).toEqual({ line: 2, col: 0 });
  });
  it("unresolved click creates the note once (never overwrites) then opens it", async () => {
    const w = await world({ "A.md": "[[Missing]]" });
    const create = vi.spyOn(w.services.vault, "create");
    await w.actions.openLink("Missing", "A.md", false);
    expect(create).toHaveBeenCalledTimes(1);
    expect(create).toHaveBeenCalledWith("Missing.md", "");
    expect(w.services.workspace.getActiveFile()?.path).toBe("Missing.md");
    expect(w.backend.files.get("Missing.md")?.text).toBe("");
    // a second click resolves to the existing file: no second create
    await w.actions.openLink("Missing", "A.md", false);
    expect(create).toHaveBeenCalledTimes(1);
  });
  it("create-on-click refuses names that could escape the vault", async () => {
    const w = await world({ "A.md": "x" });
    const create = vi.spyOn(w.services.vault, "create");
    for (const bad of ["../evil", "a/../../evil", "/abs", "x\\y", ".hidden/n"]) await w.actions.openLink(bad, "A.md", false);
    expect(create).not.toHaveBeenCalled();
  });
  it("newNotePath: root by default, source folder for path form", () => {
    expect(newNotePath("Note", "d/A.md")).toBe("Note.md");
    expect(newNotePath("sub/Note", "d/A.md")).toBe("d/sub/Note.md");
    expect(newNotePath("Note.md", "A.md")).toBe("Note.md");
    expect(newNotePath("..", "A.md")).toBeNull();
  });
  it("external urls route to the external action", async () => {
    const w = await world({ "A.md": "x" });
    await w.actions.openExternal("https://example.com");
    expect(w.external).toHaveBeenCalledWith("https://example.com");
  });
});
