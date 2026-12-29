// Widgets for Live Preview. DOM is built with createElement + textContent only: note text is
// untrusted (T-01-45) and no href is ever created from a note URL.
import { EditorView, WidgetType } from "@codemirror/view";

const isPointerEvent = (e: Event) => /^(mouse|pointer|click|touch)/.test(e.type);

export class BulletWidget extends WidgetType {
  eq(other: WidgetType): boolean {
    return other instanceof BulletWidget;
  }
  toDOM(): HTMLElement {
    const s = document.createElement("span");
    s.className = "cm-lp-bullet";
    s.textContent = "•";
    return s;
  }
  ignoreEvent(): boolean {
    return true;
  }
}

export class HrWidget extends WidgetType {
  eq(other: WidgetType): boolean {
    return other instanceof HrWidget;
  }
  toDOM(): HTMLElement {
    const s = document.createElement("span");
    s.className = "cm-hr";
    return s;
  }
  ignoreEvent(): boolean {
    return true;
  }
}

export class ImageChipWidget extends WidgetType {
  readonly label: string;
  constructor(label: string) {
    super();
    this.label = label;
  }
  eq(other: WidgetType): boolean {
    return other instanceof ImageChipWidget && other.label === this.label;
  }
  toDOM(): HTMLElement {
    const s = document.createElement("span");
    s.className = "cm-image-chip";
    s.textContent = this.label;
    return s;
  }
  ignoreEvent(): boolean {
    return true;
  }
}

/** Toggles exactly the one character between the brackets of a `[ ]` / `[x]` marker. */
export function toggleTaskAt(view: EditorView, markerFrom: number): boolean {
  const marker = view.state.doc.sliceString(markerFrom, markerFrom + 3);
  const m = /^\[([ xX])\]$/.exec(marker);
  if (!m) return false;
  view.dispatch({
    changes: { from: markerFrom + 1, to: markerFrom + 2, insert: m[1] === " " ? "x" : " " },
    userEvent: "input.toggle-task",
  });
  return true;
}

export class CheckboxWidget extends WidgetType {
  readonly checked: boolean;
  constructor(checked: boolean) {
    super();
    this.checked = checked;
  }
  eq(other: WidgetType): boolean {
    return other instanceof CheckboxWidget && other.checked === this.checked;
  }
  toDOM(view: EditorView): HTMLElement {
    const s = document.createElement("span");
    s.className = "cm-task-checkbox";
    s.setAttribute("role", "checkbox");
    s.setAttribute("aria-checked", String(this.checked));
    s.dataset.checked = String(this.checked);
    s.textContent = this.checked ? "☑" : "☐";
    s.addEventListener("mousedown", (e) => {
      e.preventDefault();
      // Re-derive the position at click time: the doc may have changed since construction.
      const pos = view.posAtDOM(s);
      toggleTaskAt(view, pos);
    });
    return s;
  }
  ignoreEvent(event: Event): boolean {
    return !isPointerEvent(event);
  }
}
