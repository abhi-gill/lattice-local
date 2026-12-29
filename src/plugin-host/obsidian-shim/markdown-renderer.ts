// MarkdownRenderer — Obsidian's "render this Markdown into an element" helper (PLGN-05).
//
// Lattice renders Markdown with ONE engine: a read-only CodeMirror 6 view in `reading` mode (Phase 1
// L-04, `markersAlwaysHidden`), mounted into the target element — NOT an HTML-string pipeline. This
// avoids the `innerHTML` sink the L-09 lint bans in shim code (D-01) and gives plugins the exact same
// rendered output as the app's own reading view (05-RESEARCH "Don't Hand-Roll"). The mounted view is
// tied to the caller's `Component` so `component.unload()` tears it down (no leaked editors).
import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import type { App } from "obsidian";
import { buildExtensions } from "../../editor/extensions";
import type { Component } from "./component";
import { register } from "./index";

export class MarkdownRenderer {
  /**
   * Render `markdown` into `el` as a read-only reading-mode CM6 view.
   * @param app A reference to the app object (unused by the CM6 path; accepted for parity).
   * @param markdown The Markdown source.
   * @param el The element to mount the reading view into.
   * @param sourcePath The note path, used as the link-resolution context for the reading view.
   * @param component Owns the view's lifecycle: `component.unload()` destroys it.
   */
  static render(app: App, markdown: string, el: HTMLElement, sourcePath: string, component: Component): Promise<void> {
    void app;
    const view = new EditorView({
      state: EditorState.create({
        doc: markdown,
        extensions: buildExtensions("reading", { path: sourcePath, text: markdown }),
      }),
      parent: el,
    });
    // Reversed on unload so a plugin's rendered Markdown never outlives its owning component.
    component.register(() => view.destroy());
    return Promise.resolve();
  }

  /**
   * @deprecated Obsidian's older signature (no `app`). Routes to {@link MarkdownRenderer.render}.
   */
  static renderMarkdown(markdown: string, el: HTMLElement, sourcePath: string, component: Component): Promise<void> {
    return MarkdownRenderer.render({} as App, markdown, el, sourcePath, component);
  }
}

register("MarkdownRenderer", MarkdownRenderer);
