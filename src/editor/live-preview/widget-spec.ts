// Single source of truth for which syntax nodes become replace WIDGETS. Both the inline plugin
// (decorations + atomicRanges) and the selection guard call widgetSpec(), so they cannot disagree.
import type { EditorState } from "@codemirror/state";
import type { WidgetType } from "@codemirror/view";
import type { SyntaxNode } from "@lezer/common";
import { isRevealed } from "./reveal";
import { BulletWidget, CheckboxWidget, HrWidget, ImageChipWidget } from "./widgets";

export interface WidgetSpec {
  from: number;
  to: number;
  /** The span whose selection overlap reveals the raw source (a line for list/rule, the node for images). */
  revealFrom: number;
  revealTo: number;
  widget: WidgetType;
}

const sameLine = (state: EditorState, from: number, to: number) =>
  state.doc.lineAt(from).number === state.doc.lineAt(to).number;

function basename(url: string): string {
  const clean = url.split(/[?#]/)[0].replace(/\/+$/, "");
  return clean.slice(clean.lastIndexOf("/") + 1) || url;
}

export function widgetSpec(node: SyntaxNode, state: EditorState): WidgetSpec | null {
  const doc = state.doc;
  switch (node.name) {
    case "ListMark": {
      const item = node.parent;
      if (item?.name !== "ListItem" || item.parent?.name !== "BulletList") return null;
      // Task items show only the checkbox, so no bullet widget there.
      if (item.getChild("Task")) return null;
      const line = doc.lineAt(node.from);
      return { from: node.from, to: node.to, revealFrom: line.from, revealTo: line.to, widget: new BulletWidget() };
    }
    case "TaskMarker": {
      if (node.to - node.from !== 3) return null;
      const line = doc.lineAt(node.from);
      const checked = /[xX]/.test(doc.sliceString(node.from + 1, node.from + 2));
      return { from: node.from, to: node.to, revealFrom: line.from, revealTo: line.to, widget: new CheckboxWidget(checked) };
    }
    case "HorizontalRule": {
      if (!sameLine(state, node.from, node.to)) return null;
      const line = doc.lineAt(node.from);
      return { from: node.from, to: node.to, revealFrom: line.from, revealTo: line.to, widget: new HrWidget() };
    }
    case "Image": {
      if (!sameLine(state, node.from, node.to)) return null;
      const marks = node.getChildren("LinkMark");
      const url = node.getChild("URL");
      const alt = marks.length >= 2 ? doc.sliceString(node.from + 2, marks[1].from).trim() : "";
      const urlText = url ? doc.sliceString(url.from, url.to) : "";
      const label = alt || basename(urlText) || "image";
      return { from: node.from, to: node.to, revealFrom: node.from, revealTo: node.to, widget: new ImageChipWidget(label) };
    }
    default:
      return null;
  }
}

/** True when the widget is currently shown (not revealed) under `state`'s selection. */
export function widgetShown(spec: WidgetSpec, state: EditorState): boolean {
  return !isRevealed(state, spec.revealFrom, spec.revealTo);
}
