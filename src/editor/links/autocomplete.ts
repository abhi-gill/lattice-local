// Autocomplete for [[note, [[note#heading, [[note#^block, and #tag. Sources are plain functions over injected
// deps so tests pass fakes. Ranking is fuzzysort (filter:false: CodeMirror must not re-filter our ranking).
import {
  autocompletion,
  type Completion,
  type CompletionContext,
  type CompletionResult,
  type CompletionSource,
} from "@codemirror/autocomplete";
import { syntaxTree } from "@codemirror/language";
import type { EditorState } from "@codemirror/state";
import type { EditorView } from "@codemirror/view";
import * as fuzzysort from "fuzzysort";
import type { MetadataCache } from "../../model/MetadataCache";
import type { TFile } from "../../model/TFile";
import type { Vault } from "../../model/Vault";
import { sourcePathFacet } from "./wikilink-display";

export interface AutocompleteDeps {
  vault: Pick<Vault, "getMarkdownFiles" | "getFileByPath">;
  metadataCache: Pick<MetadataCache, "fileToLinktext" | "getFirstLinkpathDest" | "getFileCache" | "getTags">;
  getSourcePath: (state: EditorState) => string;
}

export function defaultSourcePath(state: EditorState): string {
  return state.facet(sourcePathFacet);
}

const LIMIT = 50;
const CODE_NODES = new Set(["InlineCode", "FencedCode", "CodeBlock", "CommentBlock", "HTMLBlock", "CodeText"]);

/** Inside inline/fenced code or an HTML/comment block: never offer completions there. */
function inCode(state: EditorState, pos: number): boolean {
  for (let n: ReturnType<ReturnType<typeof syntaxTree>["resolveInner"]> | null = syntaxTree(state).resolveInner(pos, -1); n; n = n.parent) {
    if (CODE_NODES.has(n.name)) return true;
  }
  return false;
}

function inFrontmatter(state: EditorState, pos: number): boolean {
  for (let n: ReturnType<ReturnType<typeof syntaxTree>["resolveInner"]> | null = syntaxTree(state).resolveInner(pos, -1); n; n = n.parent) {
    if (n.name === "Frontmatter") return true;
  }
  return false;
}

/** Text of the current line before the cursor. */
function linePrefix(ctx: CompletionContext): { text: string; from: number } {
  const line = ctx.state.doc.lineAt(ctx.pos);
  return { text: ctx.state.doc.sliceString(line.from, ctx.pos), from: line.from };
}

/** Insert `text` replacing [from, to); closes the link with `]]` unless already there; cursor ends after `]]`. */
function finishLink(view: EditorView, from: number, to: number, text: string): void {
  const doc = view.state.doc;
  const closed = doc.sliceString(to, to + 2) === "]]";
  view.dispatch({
    changes: { from, to: closed ? to + 2 : to, insert: `${text}]]` },
    selection: { anchor: from + text.length + 2 },
    userEvent: "input.complete",
  });
}

function aliasesOf(deps: AutocompleteDeps, file: TFile): string[] {
  const fm = deps.metadataCache.getFileCache(file)?.frontmatter;
  const raw = fm?.["aliases"] ?? fm?.["alias"];
  const list = Array.isArray(raw) ? raw : typeof raw === "string" ? [raw] : [];
  return list.filter((a): a is string => typeof a === "string" && a.trim() !== "").map((a) => a.trim());
}

interface Target {
  file: TFile;
  alias: string | null;
}

/** `[[query` -> ranked note completions (basename, path, frontmatter aliases). */
export function wikilinkSource(deps: AutocompleteDeps): CompletionSource {
  return (ctx: CompletionContext): CompletionResult | null => {
    if (inCode(ctx.state, ctx.pos) || inFrontmatter(ctx.state, ctx.pos)) return null;
    const { text } = linePrefix(ctx);
    const m = /\[\[([^\]\n|#]*)$/.exec(text);
    if (!m) return null;
    const query = m[1] ?? "";
    const from = ctx.pos - query.length;
    const source = deps.getSourcePath(ctx.state);
    const files = deps.vault.getMarkdownFiles();
    const targets: Target[] = [];
    for (const file of files) {
      targets.push({ file, alias: null });
      for (const alias of aliasesOf(deps, file)) targets.push({ file, alias });
    }
    let ranked: Target[];
    if (query.trim() === "") {
      ranked = targets.filter((t) => t.alias === null).sort((a, b) => (a.file.path < b.file.path ? -1 : 1)).slice(0, LIMIT);
    } else {
      const res = fuzzysort.go(query, targets, {
        keys: [
          (t: Target) => (t.alias === null ? t.file.basename : null),
          (t: Target) => (t.alias === null ? t.file.path : null),
          (t: Target) => t.alias,
        ],
        limit: LIMIT,
        threshold: 0,
      });
      ranked = res.map((r) => r.obj);
    }
    if (ranked.length === 0) return null;
    const options: Completion[] = ranked.map((t) => {
      const linktext = deps.metadataCache.fileToLinktext(t.file, source);
      const insert = t.alias === null ? linktext : `${linktext}|${t.alias}`;
      return {
        label: t.alias ?? t.file.basename,
        detail: t.alias === null ? t.file.path : `${t.file.path}`,
        type: t.alias === null ? "file" : "keyword",
        apply: (view: EditorView, _c: Completion, f: number, to: number) => finishLink(view, f, to, insert),
      };
    });
    return { from, options, filter: false };
  };
}

/** `[[Note#` headings and `[[Note#^` block ids (`[[#` = current note). */
export function headingSource(deps: AutocompleteDeps): CompletionSource {
  return (ctx: CompletionContext): CompletionResult | null => {
    if (inCode(ctx.state, ctx.pos) || inFrontmatter(ctx.state, ctx.pos)) return null;
    const { text } = linePrefix(ctx);
    const m = /\[\[([^\]\n|#]*)#(\^?)([^\]\n|#]*)$/.exec(text);
    if (!m) return null;
    const note = m[1] ?? "";
    const blocks = m[2] === "^";
    const query = m[3] ?? "";
    const source = deps.getSourcePath(ctx.state);
    const file = note.trim() === "" ? deps.vault.getFileByPath(source) : deps.metadataCache.getFirstLinkpathDest(note.trim(), source);
    if (!file) return null;
    const cache = deps.metadataCache.getFileCache(file);
    if (!cache) return null;
    const names = blocks ? cache.blocks.map((b) => b.id) : cache.headings.map((h) => h.heading);
    const uniq = [...new Set(names)];
    const ranked = query.trim() === "" ? uniq.slice(0, LIMIT) : fuzzysort.go(query, uniq, { limit: LIMIT, threshold: 0 }).map((r) => r.target);
    if (ranked.length === 0) return null;
    const from = ctx.pos - (m[0].length - 2); // right after `[[`
    const options: Completion[] = ranked.map((name) => ({
      label: name,
      detail: file.basename,
      type: blocks ? "variable" : "property",
      apply: (view: EditorView, _c: Completion, f: number, to: number) =>
        finishLink(view, f, to, `${note}#${blocks ? "^" : ""}${name}`),
    }));
    return { from, options, filter: false };
  };
}

/** Frontmatter `tags:` line (inline list) or `- item` under `tags:`. Returns the partial word start. */
function frontmatterTagStart(ctx: CompletionContext): number | null {
  const doc = ctx.state.doc;
  const line = doc.lineAt(ctx.pos);
  const before = doc.sliceString(line.from, ctx.pos);
  const word = /[\p{L}\p{N}_\-/]*$/u.exec(before)?.[0] ?? "";
  const start = ctx.pos - word.length;
  if (/^\s*(?:tags|tag)\s*:/i.test(before)) return start;
  if (/^\s*-\s+[^:#]*$/.test(before)) {
    for (let n = line.number - 1; n >= 1; n--) {
      const t = doc.line(n).text;
      if (/^\s*-\s/.test(t)) continue;
      return /^\s*(?:tags|tag)\s*:\s*$/i.test(t) ? start : null;
    }
  }
  return null;
}

/** `#` at a tag boundary lists known tags; frontmatter `tags:` completes plain names. */
export function tagSource(deps: AutocompleteDeps): CompletionSource {
  return (ctx: CompletionContext): CompletionResult | null => {
    if (inCode(ctx.state, ctx.pos)) return null;
    const known = Object.entries(deps.metadataCache.getTags());
    const rank = (query: string): string[] => {
      const names = known.sort((a, b) => b[1] - a[1] || (a[0] < b[0] ? -1 : 1)).map(([t]) => t.replace(/^#/, ""));
      if (query === "") return names.slice(0, LIMIT);
      return fuzzysort.go(query, names, { limit: LIMIT, threshold: 0 }).map((r) => r.target);
    };
    if (inFrontmatter(ctx.state, ctx.pos)) {
      const start = frontmatterTagStart(ctx);
      if (start === null) return null;
      const names = rank(ctx.state.doc.sliceString(start, ctx.pos));
      if (names.length === 0) return null;
      return { from: start, filter: false, options: names.map((n) => ({ label: n, type: "keyword", apply: n })) };
    }
    const { text } = linePrefix(ctx);
    const m = /(?:^|\s)#([\p{L}\p{N}_\-/]*)$/u.exec(text);
    if (!m) return null;
    const query = m[1] ?? "";
    const names = rank(query);
    if (names.length === 0) return null;
    const from = ctx.pos - query.length - 1; // the '#'
    return {
      from,
      filter: false,
      options: names.map((n) => ({ label: `#${n}`, type: "keyword", apply: `#${n}` })),
    };
  };
}

/** The extension: popup on typing, default keymap (Enter/Tab accept, Esc closes). */
export function linkAutocomplete(deps: AutocompleteDeps) {
  return autocompletion({
    override: [wikilinkSource(deps), headingSource(deps), tagSource(deps)],
    activateOnTyping: true,
    defaultKeymap: true,
  });
}
