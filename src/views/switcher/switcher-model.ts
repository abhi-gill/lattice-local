// NAV-06 quick switcher model: fuzzysort ranking over {basename, path, aliases}, recents first when the
// query is empty, and the "Create <name>" option. Pure (no Svelte, no workspace) so it is unit-testable.
import * as fuzzysort from "fuzzysort";
import { newNotePath } from "../../app/link-commands";
import { toSegments, type Segment } from "../palette/palette-model";

export const MAX_RESULTS = 50;
export const MAX_RECENT = 20;

export interface SwitcherNote {
  path: string;
  basename: string;
  aliases: string[];
}

export interface SwitcherEntry {
  /** Stable list key. */
  key: string;
  /** Target note path; empty for the create entry. */
  path: string;
  /** The text matched: the basename, or an alias that points at the note. */
  label: string;
  isAlias: boolean;
  /** Basename of the target (differs from `label` for alias entries). */
  basename: string;
  folder: string;
  nameSegments: Segment[];
  folderSegments: Segment[];
  create: boolean;
}

/** `aliases` / `alias` frontmatter as a clean string list (string, comma-separated string or list). */
export function aliasesOf(frontmatter: Record<string, unknown> | null | undefined): string[] {
  if (!frontmatter) return [];
  const out: string[] = [];
  for (const key of ["aliases", "alias"]) {
    const v = frontmatter[key];
    const list = Array.isArray(v) ? v : typeof v === "string" ? v.split(",") : [];
    for (const a of list) {
      if (typeof a === "string" || typeof a === "number") {
        const s = String(a).trim();
        if (s !== "" && !out.includes(s)) out.push(s);
      }
    }
  }
  return out;
}

interface Target {
  note: SwitcherNote;
  label: string;
  isAlias: boolean;
  /** Path without the extension: what is searched and shown. */
  pathText: string;
}

const stripExt = (p: string) => p.replace(/\.md$/i, "");
const folderOf = (p: string) => (p.includes("/") ? p.slice(0, p.lastIndexOf("/")) : "");

/** Create-entry condition: a safe new path that does not exist and no note already has this exact name. */
export function canCreate(query: string, notes: readonly SwitcherNote[]): boolean {
  const q = query.trim();
  if (q === "") return false;
  const path = newNotePath(q, "");
  if (path === null) return false;
  const lower = q.toLowerCase();
  const lowerPath = path.toLowerCase();
  return !notes.some((n) => n.basename.toLowerCase() === lower || n.path.toLowerCase() === lowerPath);
}

/** Snapshot of the notes, prepared once per open; `items(query)` is cheap per keystroke. */
export function createSwitcher(notes: readonly SwitcherNote[], recents: readonly string[], activePath: string | null) {
  const targets: Target[] = [];
  for (const note of notes) {
    const pathText = stripExt(note.path);
    targets.push({ note, label: note.basename, isAlias: false, pathText });
    for (const alias of note.aliases) targets.push({ note, label: alias, isAlias: true, pathText });
  }
  const snapshot = fuzzysort.snapshot(targets, { keys: ["label", "pathText"] });

  const mk = (t: Target, nameIdx: readonly number[], pathIdx: readonly number[]): SwitcherEntry => {
    const folder = folderOf(t.note.path);
    return {
      key: `${t.note.path}\u0000${t.isAlias ? t.label : ""}`,
      path: t.note.path,
      label: t.label,
      isAlias: t.isAlias,
      basename: t.note.basename,
      folder,
      nameSegments: toSegments(t.label, nameIdx),
      folderSegments: toSegments(folder, pathIdx.filter((i) => i < folder.length)),
      create: false,
    };
  };

  const createEntry = (q: string): SwitcherEntry => ({
    key: "\u0000create",
    path: "",
    label: q,
    isAlias: false,
    basename: q,
    folder: "",
    nameSegments: [{ text: q, match: false }],
    folderSegments: [],
    create: true,
  });

  return {
    items(query: string): SwitcherEntry[] {
      const q = query.trim();
      if (q === "") {
        const byPath = new Map(notes.map((n) => [n.path, n]));
        const seen = new Set<string>();
        const out: SwitcherEntry[] = [];
        for (const p of recents.slice(0, MAX_RECENT)) {
          const n = byPath.get(p);
          if (!n || p === activePath || seen.has(p)) continue;
          seen.add(p);
          out.push(mk({ note: n, label: n.basename, isAlias: false, pathText: stripExt(n.path) }, [], []));
        }
        const rest = notes
          .filter((n) => !seen.has(n.path) && n.path !== activePath)
          .sort((a, b) => a.basename.localeCompare(b.basename) || a.path.localeCompare(b.path));
        for (const n of rest) out.push(mk({ note: n, label: n.basename, isAlias: false, pathText: stripExt(n.path) }, [], []));
        return out;
      }
      const lower = q.toLowerCase();
      const hits = fuzzysort.go(q, snapshot, {
        limit: MAX_RESULTS,
        threshold: 0,
        scoreFn: (r) => {
          const name = r[0]?.score ?? 0;
          const path = (r[1]?.score ?? 0) * 0.5; // a path-only match ranks below any decent name match
          const label = r.obj.label.toLowerCase();
          const bonus = label === lower ? 1 : label.startsWith(lower) ? 0.5 : 0;
          return Math.max(name, path) + (name > 0 ? bonus : 0);
        },
      });
      const out = hits.map((h) => mk(h.obj, h[0]?.indexes ?? [], h[1]?.indexes ?? []));
      if (canCreate(q, notes)) out.push(createEntry(q));
      return out;
    },
  };
}
