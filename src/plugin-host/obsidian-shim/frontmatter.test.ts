// Golden BYTE-stability corpus for `fileManager.processFrontMatter` (05-15 Task 1, PLGN-05,
// 05-RESEARCH Pitfall "processFrontMatter range-splice"; CLAUDE.md "never silently rewrite files,
// preserve YAML key order + comments"; threat T-05-15-1).
//
// This is the HIGHEST data-loss risk in the whole shim: a plugin edits ONE frontmatter key and we
// must move ONLY that key's bytes — key order, comments, quoting style, block scalars, blank lines,
// unrelated keys and the trailing newline must survive BYTE-FOR-BYTE. The implementation
// (frontmatter.ts) therefore range-splices over the Phase-1 01-15 yaml CST (editor/properties
// ops/locate) and NEVER re-serialises the block.
//
// The corpus is the SAME 01-15 `fixtures/yaml-edit-corpus` (reused + extended with PM-shaped nested
// maps / comment-between-keys), driven here through the processFrontMatter `fn(obj)` mutate API
// instead of the editor's op calls — proving the plugin-facing path is byte-stable too. Byte
// equality, not structural equality, is the gate.
import { describe, expect, it } from "vitest";
import corpusSrc from "../../../fixtures/yaml-edit-corpus/cases.json";
import frontmatterSrc from "./frontmatter.ts?raw";
import { editFrontMatter } from "./frontmatter";

interface Edit {
  op: "set" | "add" | "delete";
  key: string;
  value?: unknown;
  expectText: string;
}
interface Case {
  id: string;
  text: string;
  edits?: Edit[];
  invalid?: boolean;
}
const cases = corpusSrc as unknown as Case[];
const toCrlf = (s: string) => s.replace(/\r?\n/g, "\r\n");

/** An `fn(obj)` that reproduces a corpus op (set/add == assign; delete == `delete obj[key]`). */
function fnFor(e: Edit): (obj: Record<string, unknown>) => void {
  if (e.op === "delete") return (obj) => void delete obj[e.key];
  return (obj) => void (obj[e.key] = e.value);
}

// parseProperties (the CST locator) reports these three shapes invalid; processFrontMatter must
// REFUSE to touch bytes for them (data-safety: never re-serialise a block we cannot splice safely).
const INVALID_IDS = ["duplicate-keys", "agent-placeholder", "unclosed-flow"];

describe("processFrontMatter golden byte-stability corpus (01-15 reuse)", () => {
  let editCount = 0;
  for (const c of cases.filter((x) => x.edits)) {
    for (const crlf of [false, true]) {
      for (const e of c.edits!) {
        it(`${c.id} :: ${e.op} ${e.key} (${crlf ? "CRLF" : "LF"}) — only this key's bytes move`, () => {
          editCount++;
          const text = crlf ? toCrlf(c.text) : c.text;
          const expectText = crlf ? toCrlf(e.expectText) : e.expectText;
          expect(editFrontMatter(text, fnFor(e))).toBe(expectText);
        });
      }
    }
  }

  it("ran every corpus edit under both line endings", () => {
    const n = cases.reduce((a, c) => a + (c.edits?.length ?? 0), 0);
    expect(editCount).toBe(2 * n);
    expect(n).toBeGreaterThan(10);
  });
});

describe("a no-op fn never moves a byte (the common case: plugin reads, changes nothing)", () => {
  for (const c of cases.filter((x) => x.edits && !x.invalid)) {
    for (const crlf of [false, true]) {
      it(`${c.id} (${crlf ? "CRLF" : "LF"}) is byte-identical when fn mutates nothing`, () => {
        const text = crlf ? toCrlf(c.text) : c.text;
        expect(editFrontMatter(text, () => {})).toBe(text);
      });
    }
  }
});

describe("malformed frontmatter is REFUSED, never re-serialised (data-safety)", () => {
  for (const id of INVALID_IDS) {
    it(`${id}: editFrontMatter throws and the function is never allowed to corrupt it`, () => {
      const c = cases.find((x) => x.id === id)!;
      expect(() => editFrontMatter(c.text, (obj) => void (obj.injected = 1))).toThrow();
    });
  }
});

// PM-shaped golden cases authored here (nested maps, comment-between-keys sibling edit, multi-key
// mutation in ONE fn call) — the realistic project-manager usage that drove this plan.
describe("PM-shaped byte-stability cases", () => {
  it("editing a sibling leaves comments between keys byte-identical", () => {
    const text = "---\n# project meta\nname: Alpha\n# the current phase\nphase: 1\ntags:\n  - pm\n---\nbody\n";
    const out = editFrontMatter(text, (o) => void (o.phase = 2));
    expect(out).toBe("---\n# project meta\nname: Alpha\n# the current phase\nphase: 2\ntags:\n  - pm\n---\nbody\n");
  });

  it("changing one leaf of a nested map leaves the other leaves + their order untouched", () => {
    const text = "---\nschedule:\n  start: 2025-01-01\n  due: 2025-02-01\nowner: me\n---\n";
    const out = editFrontMatter(text, (o) => {
      (o.schedule as Record<string, unknown>).due = "2025-03-01";
    });
    expect(out).toBe("---\nschedule:\n  start: 2025-01-01\n  due: 2025-03-01\nowner: me\n---\n");
  });

  it("adds a new key (appended) and changes an existing one in a single fn call", () => {
    const text = "---\ntitle: Task\nstatus: open\n---\n\n# Task\n";
    const out = editFrontMatter(text, (o) => {
      o.status = "done";
      o.completed = "2025-05-01";
    });
    expect(out).toBe("---\ntitle: Task\nstatus: done\ncompleted: 2025-05-01\n---\n\n# Task\n");
  });

  it("deleting `obj[key] = undefined` removes the key like `delete` (plugin idiom)", () => {
    const text = "---\na: 1\nb: 2\nc: 3\n---\n";
    expect(editFrontMatter(text, (o) => void (o.b = undefined))).toBe("---\na: 1\nc: 3\n---\n");
  });

  it("creates a frontmatter block on a body-only note without touching the body", () => {
    const text = "# Heading\n\nSome body text.\n";
    expect(editFrontMatter(text, (o) => void (o.status = "new"))).toBe(
      "---\nstatus: new\n---\n# Heading\n\nSome body text.\n",
    );
  });
});

// The acceptance-criteria lint, asserted IN the suite so CI enforces it: the write path never
// whole-document re-serialises (no `yaml.stringify` / `.dump` / Document.toString of the block).
describe("lint: the write path never re-serialises the block", () => {
  const strip = (src: string) => src.replace(/\/\*[\s\S]*?\*\//g, "").replace(/(^|\s)\/\/.*$/gm, "");
  it("frontmatter.ts contains no stringify/dump/toString re-serialise", () => {
    const code = strip(frontmatterSrc);
    expect(code).not.toMatch(/\bstringify\b/);
    expect(code).not.toMatch(/\bdump\b/);
    expect(code).not.toMatch(/\.toString\s*\(/);
  });
});
