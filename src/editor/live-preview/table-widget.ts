// GFM table rendered as an HTML <table> block widget. Source stays the document; the widget is
// replaced by raw lines whenever the selection touches the table (render + reveal, A6/L-08).
import { EditorView, WidgetType } from "@codemirror/view";
import { renderInline } from "./render-inline";

export type Align = "left" | "center" | "right" | null;

export interface TableModel {
  header: string[];
  aligns: Align[];
  rows: string[][];
}

/** Split a table row on unescaped pipes, dropping the optional leading and trailing pipe. */
export function splitRow(line: string): string[] {
  let s = line.replace(/\r$/, "").trim();
  if (s.startsWith("|")) s = s.slice(1);
  const cells: string[] = [];
  let cur = "";
  let trailingPipe = false;
  for (let i = 0; i < s.length; i++) {
    const ch = s[i];
    if (ch === "\\" && i + 1 < s.length) {
      cur += ch + s[i + 1];
      i++;
      trailingPipe = false;
    } else if (ch === "|") {
      cells.push(cur.trim());
      cur = "";
      trailingPipe = true;
    } else {
      cur += ch;
      trailingPipe = false;
    }
  }
  if (!(trailingPipe && cur === "")) cells.push(cur.trim());
  return cells;
}

function alignOf(cell: string): Align {
  const l = cell.startsWith(":");
  const r = cell.endsWith(":");
  if (l && r) return "center";
  if (r) return "right";
  if (l) return "left";
  return null;
}

export function parseTable(source: string): TableModel {
  const lines = source.split("\n");
  const header = splitRow(lines[0] ?? "");
  const aligns = splitRow(lines[1] ?? "").map(alignOf);
  const rows = lines.slice(2).filter((l) => l.trim() !== "").map(splitRow);
  return { header, aligns, rows };
}

const isPointerEvent = (e: Event) => /^(mouse|pointer|click|touch)/.test(e.type);

export class TableWidget extends WidgetType {
  readonly source: string;
  readonly model: TableModel;
  constructor(source: string) {
    super();
    this.source = source;
    this.model = parseTable(source);
  }
  eq(other: WidgetType): boolean {
    return other instanceof TableWidget && other.source === this.source;
  }
  get estimatedHeight(): number {
    return (this.model.rows.length + 1) * 28;
  }
  toDOM(view: EditorView): HTMLElement {
    const wrap = document.createElement("div");
    wrap.className = "cm-table-widget";
    const table = document.createElement("table");
    wrap.appendChild(table);
    const { header, aligns, rows } = this.model;
    const fill = (tr: HTMLTableRowElement, cells: string[], tag: "th" | "td") => {
      for (let i = 0; i < header.length; i++) {
        const cell = document.createElement(tag);
        const align = aligns[i];
        if (align) cell.style.textAlign = align;
        cell.appendChild(renderInline(cells[i] ?? ""));
        tr.appendChild(cell);
      }
    };
    const thead = table.createTHead();
    fill(thead.insertRow(), header, "th");
    const tbody = table.createTBody();
    for (const r of rows) fill(tbody.insertRow(), r, "td");
    wrap.addEventListener("mousedown", (e) => {
      // Reveal the source: put the cursor at the table start; the field then drops the widget.
      const pos = view.posAtDOM(wrap);
      view.dispatch({ selection: { anchor: pos }, scrollIntoView: true });
      view.focus();
      e.preventDefault();
    });
    return wrap;
  }
  ignoreEvent(event: Event): boolean {
    return !isPointerEvent(event);
  }
}
