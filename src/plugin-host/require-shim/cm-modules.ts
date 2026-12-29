// Identity-preserving CodeMirror / Lezer module map (Pattern 2, Pitfall 2 — load-bearing).
//
// These are STATIC `import * as` of the exact same specifiers the editor imports
// (src/editor/extensions.ts). The bundler dedupes them to a single module instance per package,
// so the objects exposed here are byte-identical to the ones the editor uses. Handing a plugin
// THESE objects is what makes `registerEditorExtension`/`instanceof`/Facet identity work: a
// second copy of @codemirror/state would make every plugin editor-extension silently invalid.
//
// Do NOT lazy-import or re-export through a dynamic chunk: a separate chunk may get its own copy.
import * as cmState from "@codemirror/state";
import * as cmView from "@codemirror/view";
import * as cmLanguage from "@codemirror/language";
import * as cmCommands from "@codemirror/commands";
import * as cmSearch from "@codemirror/search";
import * as cmAutocomplete from "@codemirror/autocomplete";
import * as cmLint from "@codemirror/lint";
import * as lezerCommon from "@lezer/common";
import * as lezerHighlight from "@lezer/highlight";
import * as lezerLr from "@lezer/lr";

/** Module specifier => the editor's own live module object. Keys match what plugins `require()`. */
export const SHARED: Readonly<Record<string, object>> = Object.freeze({
  "@codemirror/state": cmState,
  "@codemirror/view": cmView,
  "@codemirror/language": cmLanguage,
  "@codemirror/commands": cmCommands,
  "@codemirror/search": cmSearch,
  "@codemirror/autocomplete": cmAutocomplete,
  "@codemirror/lint": cmLint,
  "@lezer/common": lezerCommon,
  "@lezer/highlight": lezerHighlight,
  "@lezer/lr": lezerLr,
});

/** True when `id` is a CM/Lezer package the editor shares with plugins. */
export function isShared(id: string): boolean {
  return Object.prototype.hasOwnProperty.call(SHARED, id);
}
