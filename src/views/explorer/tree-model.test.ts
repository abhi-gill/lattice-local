import { describe, it, expect } from "vitest";
import { TFile } from "../../model/TFile";
import { TFolder } from "../../model/TFolder";
import { countDescendants, flatten, keyAction, uniqueName, validateName, visibleWindow } from "./tree-model";

function build(paths: string[], folders: string[] = []): TFolder {
  const root = new TFolder("/");
  const map = new Map<string, TFolder>([["/", root]]);
  const ensure = (p: string): TFolder => {
    const hit = map.get(p);
    if (hit) return hit;
    const i = p.lastIndexOf("/");
    const parent = ensure(i < 0 ? "/" : p.slice(0, i));
    const f = new TFolder(p);
    f.parent = parent;
    parent.children.push(f);
    map.set(p, f);
    return f;
  };
  folders.forEach(ensure);
  for (const p of paths) {
    const i = p.lastIndexOf("/");
    const parent = ensure(i < 0 ? "/" : p.slice(0, i));
    const f = new TFile(p, { ctime: 0, mtime: 0, size: 0 });
    f.parent = parent;
    parent.children.push(f);
  }
  return root;
}

describe("flatten", () => {
  const root = build(["b.md", "A.md", "Notes/z.md", "Notes/a10.md", "Notes/a2.md", "Inbox/x.md"]);
  it("puts folders first and sorts case-insensitively with numeric collation", () => {
    const rows = flatten(root, new Set(["Notes"]));
    expect(rows.map((r) => r.node.path)).toEqual([
      "Inbox",
      "Notes",
      "Notes/a2.md",
      "Notes/a10.md",
      "Notes/z.md",
      "A.md",
      "b.md",
    ]);
    expect(rows.map((r) => r.depth)).toEqual([0, 0, 1, 1, 1, 0, 0]);
  });
  it("hides descendants of collapsed folders and reports expanded", () => {
    const rows = flatten(root, new Set());
    expect(rows.map((r) => r.node.path)).toEqual(["Inbox", "Notes", "A.md", "b.md"]);
    expect(rows[0]!.expanded).toBe(false);
    expect(flatten(root, new Set(["Inbox"]))[0]!.expanded).toBe(true);
  });
});

describe("visibleWindow", () => {
  const rows = { length: 5000 };
  it("computes totals and offsets", () => {
    const w = visibleWindow(rows, 0, 480);
    expect(w.totalHeight).toBe(5000 * 24);
    expect(w.start).toBe(0);
    expect(w.end).toBe(20 + 8);
  });
  it("bounds the rendered rows at 5,000 rows for any scroll position", () => {
    const vp = 600;
    for (const s of [0, 1, 23, 24, 12345, 60000, 119000, 5000 * 24]) {
      const w = visibleWindow(rows, s, vp);
      expect(w.end - w.start).toBeLessThanOrEqual(vp / 24 + 2 * 8 + 1);
      expect(w.end).toBeLessThanOrEqual(5000);
      expect(w.offsetTop).toBe(w.start * 24);
    }
  });
  it("handles empty lists", () => {
    expect(visibleWindow({ length: 0 }, 0, 400)).toEqual({ start: 0, end: 0, offsetTop: 0, totalHeight: 0 });
  });
});

describe("uniqueName", () => {
  it("counts up Obsidian style", () => {
    const folder = build(["Untitled.md", "Untitled 1.md"]);
    expect(uniqueName(folder)).toBe("Untitled 2.md");
    expect(uniqueName(build([]))).toBe("Untitled.md");
    expect(uniqueName(build(["untitled.md"]))).toBe("Untitled 1.md");
    expect(uniqueName(build(["New"]), "New", "")).toBe("New 1");
  });
});

describe("validateName", () => {
  it("rejects unsafe names", () => {
    for (const bad of ["", "  ", "a/b", "a\\b", "..", "a..b", ".hidden"]) expect(validateName(bad)).not.toBeNull();
    expect(validateName("Fine name.md")).toBeNull();
  });
});

describe("countDescendants", () => {
  it("counts nested entries", () => {
    expect(countDescendants(build(["a/b/c.md", "a/d.md"]).children[0] as TFolder)).toBe(3);
  });
});

describe("keyAction", () => {
  const root = build(["Notes/a.md", "Notes/b.md", "r.md"]);
  const collapsed = flatten(root, new Set());
  const open = flatten(root, new Set(["Notes"]));
  it("moves focus up and down within bounds", () => {
    expect(keyAction(open, 0, "ArrowDown")).toEqual({ type: "focus", index: 1 });
    expect(keyAction(open, 0, "ArrowUp")).toEqual({ type: "none" });
    expect(keyAction(open, 3, "ArrowDown")).toEqual({ type: "none" });
  });
  it("Right expands then enters; Left collapses then goes to parent", () => {
    expect(keyAction(collapsed, 0, "ArrowRight")).toEqual({ type: "expand", path: "Notes" });
    expect(keyAction(open, 0, "ArrowRight")).toEqual({ type: "focus", index: 1 });
    expect(keyAction(open, 0, "ArrowLeft")).toEqual({ type: "collapse", path: "Notes" });
    expect(keyAction(open, 2, "ArrowLeft")).toEqual({ type: "focus", index: 0 });
  });
  it("Enter opens files and toggles folders", () => {
    const a = keyAction(open, 1, "Enter");
    expect(a.type).toBe("open");
    expect(keyAction(collapsed, 0, "Enter")).toEqual({ type: "expand", path: "Notes" });
    expect(keyAction(open, 0, "Enter")).toEqual({ type: "collapse", path: "Notes" });
  });
});
