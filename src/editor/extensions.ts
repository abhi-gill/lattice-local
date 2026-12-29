// Single composition point for the editor extension set. Later plans append mode-specific parts
// (Live Preview decorations, etc.) through `ctx.extra` / `buildExtensions`.
import { defaultKeymap, history, historyKeymap, indentWithTab } from "@codemirror/commands";
import { markdown, markdownLanguage } from "@codemirror/lang-markdown";
import { defaultHighlightStyle, indentUnit, syntaxHighlighting } from "@codemirror/language";
import { languages } from "@codemirror/language-data";
import { search, searchKeymap } from "@codemirror/search";
import { type Extension } from "@codemirror/state";
import { markdownExtensions as grammarExtensions } from "./grammar";
import { modeCompartment, modeExtensions, type EditorMode } from "./modes";
import { detectIndentUnit } from "./live-preview/lists";
import { linkAutocomplete, type AutocompleteDeps } from "./links/autocomplete";
import { linkActionsFacet, linkFollow, type LinkActions } from "./links/follow";
import { linkResolverFacet, sourcePathFacet, type LinkResolverFn } from "./links/wikilink-display";
import { drawSelection, EditorView, highlightSpecialChars, keymap } from "@codemirror/view";
// Plugin-compat (05-12): the editor-field family + the `pluginExtensions` Compartment the obsidian
// shim owns. Composed here so `registerEditorExtension` / `workspace.updateOptions()` can reconfigure
// the real editor (Pattern 5, Pitfall 8). Inert when no plugin has registered — zero Phase-1 impact.
import { pluginHostEditorExtensions } from "../plugin-host/obsidian-shim/editor-fields";

// Structural type so we do not need a direct @lezer/markdown import here.
export type MarkdownExtensions = NonNullable<Parameters<typeof markdown>[0]>["extensions"];

export interface ExtCtx {
  markdownExtensions?: MarkdownExtensions;
  extra?: Extension[];
  /** Link wiring: resolver for unresolved styling and the actions behind link clicks. */
  links?: { resolver: LinkResolverFn; actions: LinkActions; autocomplete?: AutocompleteDeps };
}

export type { EditorMode } from "./modes";

export function baseExtensions(ctx: ExtCtx = {}): Extension[] {
  return [
    history(),
    drawSelection(),
    EditorView.lineWrapping,
    highlightSpecialChars(),
    markdown({ base: markdownLanguage, extensions: ctx.markdownExtensions ?? [], codeLanguages: languages }),
    syntaxHighlighting(defaultHighlightStyle, { fallback: true }),
    keymap.of([...defaultKeymap, ...historyKeymap, ...searchKeymap, indentWithTab]),
    search({ top: true }),
    ...(ctx.extra ?? []),
  ];
}

export { modeCompartment, modeCompartment as lpCompartment, modeExtensions, setMode } from "./modes";

/** Per-note parts: the note's own path is the resolution context for its links. */
export function buildExtensions(
  mode: EditorMode = "live",
  note?: { path: string; text: string },
  ctx: ExtCtx = {},
): Extension[] {
  return [
    [
      sourcePathFacet.of(note?.path ?? ""),
      linkFollow,
      ...(ctx.links ? [linkResolverFacet.of(ctx.links.resolver), linkActionsFacet.of(ctx.links.actions)] : []),
      ...(ctx.links?.autocomplete ? [linkAutocomplete(ctx.links.autocomplete)] : []),
    ],
    ...baseExtensions({ ...ctx, markdownExtensions: ctx.markdownExtensions ?? grammarExtensions }),
    indentUnit.of(detectIndentUnit(note?.text ?? "")),
    modeCompartment.of(modeExtensions(mode)),
    ...pluginHostEditorExtensions(),
  ];
}
