// Real-vault editor-level byte stability (EDIT-02, EDIT-03; plan 01-27).
// For every note, the FULL live extension set is mounted in a real EditorView and the document is
// serialized without an edit: the bytes must equal the original. Failure messages carry the file
// INDEX and byte offset only, never a name or text (T-00-21 / T-01-93).
// LATTICE_FIXTURE_VAULT unset => the real-vault pass is skipped (partial); the synthetic corpus always runs.
import { readFileSync, readdirSync, statSync } from "node:fs";
import { extname, join, relative, resolve } from "node:path";
import { EditorView } from "@codemirror/view";
import { describe, expect, it } from "vitest";
import { buildExtensions } from "./extensions";
import { openBuffer, serialize, type BufferMeta } from "./buffer";
import { addProperty, deleteProperty, setProperty } from "./properties/ops";
import { parseProperties } from "./properties/locate";
import { noteFromBytes } from "../testing/note-from-bytes";

const SYNTHETIC = resolve(__dirname, "../../fixtures/synthetic-vault");
const REAL = process.env.LATTICE_FIXTURE_VAULT;

const TEXT_EXT = new Set([".md", ".canvas", ".base"]);

function listFiles(root: string): string[] {
  const out: string[] = [];
  const walk = (dir: string) => {
    for (const e of readdirSync(dir, { withFileTypes: true }).sort((a, b) => a.name.localeCompare(b.name))) {
      if (e.name === ".git") continue;
      const p = join(dir, e.name);
      if (e.isDirectory()) walk(p);
      else if (e.isFile() && TEXT_EXT.has(extname(e.name))) out.push(p);
    }
  };
  walk(root);
  return out;
}

function firstDiff(a: string, b: string): number {
  const n = Math.min(a.length, b.length);
  for (let i = 0; i < n; i++) if (a[i] !== b[i]) return i;
  return a.length === b.length ? -1 : n;
}

type Serializer = (view: EditorView, meta: BufferMeta) => string;
const verbatim: Serializer = (view, meta) => serialize(view.state, meta);
/** Deliberately lossy: whole-document getter always joins with LF and drops the BOM. */
const lossy: Serializer = (view) => view.state.doc.toString();

interface Opened {
  view: EditorView;
  meta: BufferMeta;
  original: string;
}

function mount(rel: string, bytes: Uint8Array): Opened | "refused" {
  let note;
  try {
    note = noteFromBytes(bytes);
  } catch {
    return "refused";
  }
  const { state, meta } = openBuffer(rel, note, buildExtensions("live", { path: rel, text: note.text }));
  const view = new EditorView({ state, parent: document.createElement("div") });
  view.requestMeasure();
  view.update([]);
  return { view, meta, original: note.text };
}

interface Report {
  checked: number;
  refused: number;
  noopMismatches: { index: number; offset: number }[];
  propMismatches: { index: number; step: string; offset: number }[];
  editMismatches: { index: number; where: string }[];
  propertyFiles: number;
}

function runCorpus(files: { rel: string; bytes: Uint8Array }[], serializer: Serializer, deep: boolean): Report {
  const r: Report = { checked: 0, refused: 0, noopMismatches: [], propMismatches: [], editMismatches: [], propertyFiles: 0 };
  files.forEach((f, index) => {
    const o = mount(f.rel, f.bytes);
    if (o === "refused") {
      r.refused++;
      return;
    }
    r.checked++;
    try {
      const out = serializer(o.view, o.meta);
      const off = firstDiff(out, o.original);
      if (off !== -1) r.noopMismatches.push({ index, offset: off });
      if (!deep || o.meta.readOnly) return;

      // Property idempotence.
      const props = parseProperties(o.view.state);
      if (props.status === "ok") {
        r.propertyFiles++;
        const before = o.view.state.sliceDoc();
        const check = (step: string, state: typeof o.view.state) => {
          const d = firstDiff(state.sliceDoc(), before);
          if (d !== -1) r.propMismatches.push({ index, step, offset: d });
        };
        for (const e of props.entries) {
          if (!["string", "number", "boolean"].includes(e.kind) || e.flow || e.block) continue;
          const change = setProperty(o.view.state, e.key, e.value as string | number | boolean);
          const next = change ? o.view.state.update({ changes: change }).state : o.view.state;
          check("set-same", next);
        }
        const add = addProperty(o.view.state, "__lattice_probe__", "x");
        if (add) {
          const withKey = o.view.state.update({ changes: add }).state;
          const del = deleteProperty(withKey, "__lattice_probe__");
          const back = del ? withKey.update({ changes: del }).state : withKey;
          check("add-delete", back);
        }
      }

      // One-character edit locality at start, middle and end.
      const len = o.view.state.doc.length;
      for (const [where, pos] of [["start", 0], ["middle", Math.floor(len / 2)], ["end", len]] as const) {
        const after = serialize(o.view.state.update({ changes: { from: pos, insert: "X" } }).state, o.meta);
        const orig = serialize(o.view.state, o.meta);
        let p = 0;
        while (p < orig.length && p < after.length && orig[p] === after[p]) p++;
        let s = 0;
        while (s < orig.length - p && orig[orig.length - 1 - s] === after[after.length - 1 - s]) s++;
        const insertedOk = after.length === orig.length + 1 && p + s >= orig.length && after.includes("X");
        if (!insertedOk) r.editMismatches.push({ index, where });
      }
    } finally {
      o.view.destroy();
    }
  });
  return r;
}

/** size+mtime of every file (all extensions, .git excluded): proves viewing wrote nothing. */
function stamp(root: string): string[] {
  const out: string[] = [];
  const walk = (dir: string) => {
    for (const e of readdirSync(dir, { withFileTypes: true }).sort((a, b) => a.name.localeCompare(b.name))) {
      if (e.name === ".git") continue;
      const p = join(dir, e.name);
      if (e.isDirectory()) walk(p);
      else if (e.isFile()) {
        const st = statSync(p);
        out.push(`${relative(root, p)}|${st.size}|${st.mtimeMs}`);
      }
    }
  };
  walk(root);
  return out;
}

function load(root: string) {
  return listFiles(root).map((p) => ({ rel: relative(root, p), bytes: new Uint8Array(readFileSync(p)) }));
}

describe("synthetic corpus (always runs)", () => {
  const files = load(SYNTHETIC);

  it("no-op round trip, property idempotence and edit locality", () => {
    const r = runCorpus(files, verbatim, true);
    console.log(`synthetic: checked=${r.checked} refused=${r.refused} propertyFiles=${r.propertyFiles}`);
    expect(r.checked).toBeGreaterThan(10);
    expect(r.noopMismatches).toEqual([]);
    expect(r.propMismatches).toEqual([]);
    expect(r.editMismatches).toEqual([]);
  });

  it("negative control: a lossy serializer is detected on the CRLF/BOM fixtures", () => {
    const r = runCorpus(files, lossy, false);
    expect(r.noopMismatches.length).toBeGreaterThan(0);
    // The detected set must include a CRLF file and a BOM file.
    const crlfIdx = files.findIndex((f) => f.rel.endsWith("crlf.md"));
    const bomIdx = files.findIndex((f) => f.rel.endsWith("bom.md"));
    const hit = new Set(r.noopMismatches.map((m) => m.index));
    expect(hit.has(crlfIdx)).toBe(true);
    expect(hit.has(bomIdx)).toBe(true);
  });
});

describe("real vault (pinned clone)", () => {
  it.skipIf(!REAL)("every note round-trips byte-for-byte through the full editor stack", () => {
    const before = stamp(REAL as string);
    const files = load(REAL as string);
    const r = runCorpus(files, verbatim, true);
    // No-write sweep: opening/serializing every note left every file (size, mtime) untouched.
    expect(stamp(REAL as string)).toEqual(before);
    console.log(`real vault: no-write sweep over ${before.length} files untouched`);
    console.log(
      `real vault: checked=${r.checked} refused=${r.refused} noopMismatches=${r.noopMismatches.length} ` +
        `propertyFiles=${r.propertyFiles} propMismatches=${r.propMismatches.length} editMismatches=${r.editMismatches.length}`,
    );
    expect(r.refused).toBe(0);
    expect(r.checked).toBeGreaterThanOrEqual(37);
    expect(r.noopMismatches).toEqual([]);
    expect(r.propMismatches).toEqual([]);
    expect(r.editMismatches).toEqual([]);
  });

  it("reports partial mode when the real vault is not configured", () => {
    if (!REAL) console.log("partial: real vault skipped (LATTICE_FIXTURE_VAULT unset)");
  });
});
