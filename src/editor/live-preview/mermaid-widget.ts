// Block widget for a rendered ```mermaid fence. Renders asynchronously; on any failure it shows the
// raw source in a <pre><code> (never throws). Built with createElement/textContent only.
import { EditorView, WidgetType } from "@codemirror/view";
import { renderMermaid } from "./mermaid";

const isPointerEvent = (e: Event) => /^(mouse|pointer|click|touch)/.test(e.type);

export function codeFallback(code: string): HTMLElement {
  const pre = document.createElement("pre");
  pre.className = "cm-mermaid-fallback";
  const c = document.createElement("code");
  c.textContent = code;
  pre.appendChild(c);
  return pre;
}

export class MermaidWidget extends WidgetType {
  constructor(readonly code: string) {
    super();
  }
  eq(other: WidgetType): boolean {
    return other instanceof MermaidWidget && other.code === this.code;
  }
  get estimatedHeight(): number {
    return 180;
  }
  toDOM(view: EditorView): HTMLElement {
    const wrap = document.createElement("div");
    wrap.className = "cm-mermaid";
    wrap.setAttribute("data-state", "loading");
    const settle = (state: "ready" | "error", child: Node) => {
      wrap.setAttribute("data-state", state);
      wrap.replaceChildren(child);
      view.requestMeasure(); // height changed after the async render
    };
    renderMermaid(this.code).then(
      (svg) => settle("ready", svg),
      () => settle("error", codeFallback(this.code)),
    );
    wrap.addEventListener("mousedown", (e) => {
      view.dispatch({ selection: { anchor: view.posAtDOM(wrap) }, scrollIntoView: true });
      view.focus();
      e.preventDefault();
    });
    return wrap;
  }
  ignoreEvent(event: Event): boolean {
    return !isPointerEvent(event);
  }
}
