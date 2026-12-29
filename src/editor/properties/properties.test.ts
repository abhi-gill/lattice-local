import { describe, expect, it } from "vitest";
import opsSrc from "./ops.ts?raw";
import locateSrc from "./locate.ts?raw";
import { EditorState } from "@codemirror/state";
import corpus from "../../../fixtures/yaml-edit-corpus/cases.json";
import { locateFrontmatter, parseProperties } from "./locate";
import { addProperty, deleteProperty, setProperty } from "./ops";
import type { PropertyValue } from "./types";

interface Edit {
  op: "set" | "add" | "delete";
  key: string;
  value?: PropertyValue;
  expectText: string;
}
interface Case {
  id: string;
  text: string;
  edits?: Edit[];
  invalid?: boolean;
}
const cases = corpus as unknown as Case[];
const BOM = "﻿";

function toState(text: string, crlf: boolean): { state: EditorState; bom: boolean } {
  const bom = text.startsWith(BOM);
  const body = bom ? text.slice(1) : text;
  const doc = body;
  crlf = crlf || body.includes("\r\n"); // natively-CRLF corpus text opens with the CRLF separator in both variants
  const exts = crlf ? [EditorState.lineSeparator.of("\r\n")] : [];
  return { state: EditorState.create({ doc, extensions: exts }), bom };
}

function apply(state: EditorState, spec: ReturnType<typeof setProperty>): string {
  const next = spec ? state.update({ changes: spec }).state : state;
  return next.sliceDoc();
}

function run(state: EditorState, e: Edit) {
  if (e.op === "set") return setProperty(state, e.key, e.value as PropertyValue);
  if (e.op === "add") return addProperty(state, e.key, e.value as PropertyValue);
  return deleteProperty(state, e.key);
}

const toCrlf = (s: string) => s.replace(/\r?\n/g, "\r\n");
let editCount = 0;

describe("yaml edit corpus (byte-exact)", () => {
  for (const c of cases.filter((x) => x.edits)) {
    for (const crlf of [false, true]) {
      for (const e of c.edits!) {
        const name = `${c.id} :: ${e.op} ${e.key} (${crlf ? "CRLF" : "LF"})`;
        it(name, () => {
          editCount++;
          // the CRLF variant of an LF case converts every line break; cases that are already CRLF stay as is
          const text = crlf ? toCrlf(c.text) : c.text;
          const expectText = crlf ? toCrlf(e.expectText) : e.expectText;
          const { state, bom } = toState(text, crlf);
          const out = apply(state, run(state, e));
          expect((bom ? BOM : "") + out).toBe(expectText);
        });
      }
    }
  }

  it("covers 2 x edit entries", () => {
    const n = cases.reduce((a, c) => a + (c.edits?.length ?? 0), 0);
    expect(editCount).toBe(2 * n);
  });
});

describe("invalid frontmatter refuses every edit", () => {
  for (const id of ["duplicate-keys", "agent-placeholder", "unclosed-flow"]) {
    it(id, () => {
      const c = cases.find((x) => x.id === id)!;
      const { state } = toState(c.text, false);
      expect(parseProperties(state).status).toBe("invalid");
      expect(setProperty(state, "a", 1)).toBeNull();
      expect(addProperty(state, "zz", 1)).toBeNull();
      expect(deleteProperty(state, "a")).toBeNull();
    });
  }
});

describe("targeted behaviour", () => {
  const st = (t: string, crlf = false) => toState(t, crlf).state;

  it("locates the frontmatter and LF-joined yaml text", () => {
    const r = locateFrontmatter(st("---\r\na: 1\r\nb: 2\r\n---\r\nx", true))!;
    expect(r.yamlText).toBe("a: 1\nb: 2");
    expect(r.closeFrom).toBe(r.textTo + 1);
  });

  it("reports kinds, flow style and raw text", () => {
    const p = parseProperties(st("---\nt: [a, b]\nn: 3\nd: 2024-01-02\nb: true\nz:\no:\n  k: v\ns: 'q'\n---\n"));
    expect(p.status).toBe("ok");
    if (p.status !== "ok") return;
    const k = Object.fromEntries(p.entries.map((e) => [e.key, e]));
    expect(k.t.kind).toBe("list");
    expect(k.t.flow).toBe(true);
    expect(k.n.kind).toBe("number");
    expect(k.d.kind).toBe("date-like");
    expect(k.b.kind).toBe("boolean");
    expect(k.z.kind).toBe("null");
    expect(k.o.kind).toBe("object");
    expect(k.s.quote).toBe("single");
    expect(k.d.raw).toBe("2024-01-02");
  });

  it("none when there is no frontmatter", () => {
    expect(parseProperties(st("body")).status).toBe("none");
  });

  it("flow list stays flow after set", () => {
    const s = st("---\ntags: [a, b] # c\n---\n");
    expect(apply(s, setProperty(s, "tags", ["x", "y", "z"]))).toBe("---\ntags: [x, y, z] # c\n---\n");
  });

  it("block list keeps its indentation after set", () => {
    const s = st("---\ntags:\n    - a\nx: 1\n---\n");
    expect(apply(s, setProperty(s, "tags", ["q", "r"]))).toBe("---\ntags:\n    - q\n    - r\nx: 1\n---\n");
  });

  it("scalar to block list and back", () => {
    const s = st("---\ntags: a # c\nx: 1\n---\n");
    const out = apply(s, setProperty(s, "tags", ["a", "b"]));
    expect(out).toBe("---\ntags:\n  - a\n  - b # c\nx: 1\n---\n");
    const s2 = st("---\ntags:\n  - a\nx: 1\n---\n");
    expect(apply(s2, setProperty(s2, "tags", "one"))).toBe("---\ntags: one\nx: 1\n---\n");
  });

  it("set on an empty value inserts after the colon", () => {
    const s = st("---\na:\nb: 1\n---\n");
    expect(apply(s, setProperty(s, "a", "v"))).toBe("---\na: v\nb: 1\n---\n");
  });

  it("values that look like yaml syntax are quoted (T-01-54)", () => {
    const s = st("---\na: 1\n---\n");
    expect(apply(s, setProperty(s, "a", "b # c"))).toBe('---\na: "b # c"\n---\n');
    expect(apply(s, setProperty(s, "a", "x\ny: z"))).toBe('---\na: "x\\ny: z"\n---\n');
    expect(apply(s, setProperty(s, "a", "- x"))).toBe('---\na: "- x"\n---\n');
    const out = apply(s, addProperty(s, "k: j", "v"));
    expect(parseProperties(st(out)).status).toBe("ok");
  });

  it("no-op set returns null", () => {
    const s = st("---\na: 1\n---\n");
    expect(setProperty(s, "a", 1)).toBeNull();
  });

  it("delete keeps the comment line above", () => {
    const s = st("---\n# note\na: 1\nb: 2\n---\n");
    expect(apply(s, deleteProperty(s, "a"))).toBe("---\n# note\nb: 2\n---\n");
  });

  it("delete of the last key leaves the fences", () => {
    const s = st("---\na: 1\n---\nbody");
    expect(apply(s, deleteProperty(s, "a"))).toBe("---\n---\nbody");
  });

  it("oversized frontmatter is reported invalid, not parsed", () => {
    const big = "---\n" + "a: " + "x".repeat(101 * 1024) + "\n---\n";
    expect(parseProperties(st(big)).status).toBe("invalid");
  });

  it("alias bomb is rejected", () => {
    const lines = ["a: &a [x,x,x,x,x,x,x,x,x]"];
    let prev = "a";
    for (let i = 0; i < 12; i++) {
      const n = "b" + i;
      lines.push(`${n}: &${n} [${Array(9).fill("*" + prev).join(",")}]`);
      prev = n;
    }
    const p = parseProperties(st("---\n" + lines.join("\n") + "\n---\n"));
    expect(p.status).toBe("invalid");
  });
});

describe("seeded splice locality", () => {
  function rng(seed: number) {
    let s = seed >>> 0;
    return () => {
      s = (s * 1664525 + 1013904223) >>> 0;
      return s / 2 ** 32;
    };
  }
  const values: PropertyValue[] = ["new", 42, true, "a: b", ["p", "q"], "multi\nline"];

  it("0 bytes change outside the splice for every key of every entry", () => {
    const rand = rng(1234);
    let checked = 0;
    for (const c of cases) {
      for (const crlf of [false, true]) {
        const { state } = toState(crlf ? toCrlf(c.text) : c.text, crlf);
        const p = parseProperties(state);
        if (p.status !== "ok") continue;
        for (const entry of p.entries) {
          const v = values[Math.floor(rand() * values.length)];
          for (const spec of [setProperty(state, entry.key, v), deleteProperty(state, entry.key)]) {
            if (!spec || Array.isArray(spec)) continue;
            const s = spec as { from: number; to?: number; insert?: string };
            const before = state.sliceDoc();
            const after = apply(state, spec);
            const to = s.to ?? s.from;
            const lb = state.lineBreak;
            const head = state.sliceDoc(0, s.from);
            const tail = state.sliceDoc(to);
            expect(after.startsWith(head), `${c.id}/${entry.key} head`).toBe(true);
            expect(after.endsWith(tail), `${c.id}/${entry.key} tail`).toBe(true);
            expect(after.length - head.length - tail.length).toBe(joinInsert(s.insert ?? "", lb).length);
            expect(before.startsWith(head)).toBe(true);
            // the replaced span lies within a single property's lines
            const touched = before.slice(head.length, before.length - tail.length);
            for (const other of p.entries) {
              if (other.key === entry.key) continue;
              expect(touched.includes(`\n${other.key}:`), `${c.id}/${entry.key} leaked into ${other.key}`).toBe(false);
            }
            checked++;
          }
        }
      }
    }
    expect(checked).toBeGreaterThan(20);
  });

  function joinInsert(s: string, lb: string) {
    return s.split(/\r?\n/).join(lb);
  }
});

describe("lint: never serialise the parsed buffer document", () => {
  const strip = (src: string) => src.replace(/\/\*[\s\S]*?\*\//g, "").replace(/(^|\s)\/\/.*$/gm, "");
  function violations(src: string): string[] {
    const bad: string[] = [];
    for (const m of strip(src).matchAll(/([A-Za-z_$][\w$]*)\s*\.\s*toString\s*\(/g)) {
      if (m[1] !== "fresh") bad.push(m[0]);
    }
    return bad;
  }

  it("ops.ts and locate.ts only call toString on a fresh Document", () => {
    for (const [f, src] of [["ops.ts", opsSrc], ["locate.ts", locateSrc]] as const) {
      expect(violations(src), f).toEqual([]);
      expect(strip(src)).not.toMatch(/\b(parsed|doc)\w*\s*\.\s*toString\s*\(/);
    }
  });

  it("the lint detects offending calls", () => {
    expect(violations("const t = parsed.toString();")).toHaveLength(1);
    expect(violations("x = doc.toString({lineWidth:0})")).toHaveLength(1);
    expect(violations("fresh.toString(OPTS)")).toEqual([]);
  });
});

describe("setting a property to its current value is a no-op (found by the real-vault gate, 01-27)", () => {
  it("leaves block scalars and quoting untouched", () => {
    const state = EditorState.create({ doc: "---\ndescription: |\n  line one\n  line two\nq: 'x'\nn: 3\n---\nbody" });
    const props = parseProperties(state);
    if (props.status !== "ok") throw new Error("expected ok");
    const d = props.entries.find((e) => e.key === "description")!;
    expect(setProperty(state, "description", d.value as string)).toBeNull();
    expect(setProperty(state, "q", "x")).toBeNull();
    expect(setProperty(state, "n", 3)).toBeNull();
  });
});
