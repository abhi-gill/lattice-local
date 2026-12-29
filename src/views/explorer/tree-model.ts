// Pure explorer logic: flattening, windowing, naming, keyboard navigation. No DOM, no Svelte.
import { TFile } from "../../model/TFile";
import { TFolder, type TAbstractFile } from "../../model/TFolder";

export interface Row {
  node: TAbstractFile;
  depth: number;
  kind: "folder" | "file";
  expanded: boolean;
}

const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: "base" });

export function compareNodes(a: TAbstractFile, b: TAbstractFile): number {
  const af = a instanceof TFolder;
  const bf = b instanceof TFolder;
  if (af !== bf) return af ? -1 : 1;
  return collator.compare(a.name, b.name) || (a.name < b.name ? -1 : a.name > b.name ? 1 : 0);
}

/** Depth-first rows: folders before files, case-insensitive numeric order, collapsed folders hide children. */
export function flatten(root: TFolder, expanded: ReadonlySet<string>): Row[] {
  const out: Row[] = [];
  const walk = (folder: TFolder, depth: number) => {
    for (const node of [...folder.children].sort(compareNodes)) {
      if (node instanceof TFolder) {
        const open = expanded.has(node.path);
        out.push({ node, depth, kind: "folder", expanded: open });
        if (open) walk(node, depth + 1);
      } else {
        out.push({ node, depth, kind: "file", expanded: false });
      }
    }
  };
  walk(root, 0);
  return out;
}

export interface Window {
  start: number;
  end: number;
  offsetTop: number;
  totalHeight: number;
}

export function visibleWindow(
  rows: { length: number },
  scrollTop: number,
  viewportHeight: number,
  rowHeight = 24,
  overscan = 8,
): Window {
  const n = rows.length;
  const first = Math.floor(Math.max(0, scrollTop) / rowHeight);
  const last = Math.ceil((Math.max(0, scrollTop) + Math.max(0, viewportHeight)) / rowHeight);
  const start = Math.min(n, Math.max(0, first - overscan));
  const end = Math.min(n, Math.max(start, last + overscan));
  return { start, end, offsetTop: start * rowHeight, totalHeight: n * rowHeight };
}

/** Obsidian style: "Untitled.md", "Untitled 1.md", "Untitled 2.md"... Case-insensitive collision check. */
export function uniqueName(folder: TFolder, base = "Untitled", ext = ".md"): string {
  const taken = new Set(folder.children.map((c) => c.name.toLowerCase()));
  let name = `${base}${ext}`;
  for (let i = 1; taken.has(name.toLowerCase()); i++) name = `${base} ${i}${ext}`;
  return name;
}

/** T-01-32: a single path segment, no separators, no "..", no leading dot. Returns an error or null. */
export function validateName(name: string): string | null {
  const n = name.trim();
  if (n.length === 0) return "Name cannot be empty";
  if (n.includes("/") || n.includes("\\")) return "Name cannot contain / or \\";
  if (n.includes("..")) return "Name cannot contain ..";
  if (n.startsWith(".")) return "Name cannot start with a dot";
  return null;
}

export function joinPath(folder: TFolder, name: string): string {
  return folder.path === "/" ? name : `${folder.path}/${name}`;
}

export function countDescendants(folder: TFolder): number {
  let n = 0;
  for (const c of folder.children) n += 1 + (c instanceof TFolder ? countDescendants(c) : 0);
  return n;
}

export type KeyAction =
  | { type: "focus"; index: number }
  | { type: "expand"; path: string }
  | { type: "collapse"; path: string }
  | { type: "open"; file: TFile }
  | { type: "none" };

/** Tree keyboard model (WAI-ARIA treeview). `index` is the focused row. */
export function keyAction(rows: Row[], index: number, key: string): KeyAction {
  const row = rows[index];
  if (!row) return rows.length > 0 && (key === "ArrowDown" || key === "ArrowUp") ? { type: "focus", index: 0 } : { type: "none" };
  switch (key) {
    case "ArrowDown":
      return index + 1 < rows.length ? { type: "focus", index: index + 1 } : { type: "none" };
    case "ArrowUp":
      return index > 0 ? { type: "focus", index: index - 1 } : { type: "none" };
    case "Home":
      return { type: "focus", index: 0 };
    case "End":
      return { type: "focus", index: rows.length - 1 };
    case "ArrowRight":
      if (row.kind !== "folder") return { type: "none" };
      if (!row.expanded) return { type: "expand", path: row.node.path };
      return rows[index + 1] && rows[index + 1]!.depth > row.depth ? { type: "focus", index: index + 1 } : { type: "none" };
    case "ArrowLeft": {
      if (row.kind === "folder" && row.expanded) return { type: "collapse", path: row.node.path };
      for (let i = index - 1; i >= 0; i--) if (rows[i]!.depth < row.depth) return { type: "focus", index: i };
      return { type: "none" };
    }
    case "Enter":
      if (row.kind === "file") return { type: "open", file: row.node as TFile };
      return row.expanded ? { type: "collapse", path: row.node.path } : { type: "expand", path: row.node.path };
    default:
      return { type: "none" };
  }
}

export interface MenuItem {
  label: string;
  onselect: () => void;
  danger?: boolean;
}

/** App KV (UI state only) as the explorer sees it. */
export interface StateKV {
  get(key: string): Promise<string | null>;
  set(key: string, value: string): Promise<void>;
}
