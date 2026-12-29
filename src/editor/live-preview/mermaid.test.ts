import { afterEach, beforeAll, describe, expect, it } from "vitest";
import type { EditorView } from "@codemirror/view";
import { baseExtensions } from "../extensions";
import { markdownExtensions } from "../grammar";
import { markersAlwaysHidden } from "./reveal";
import { decoSnapshot, makeView, selectAt } from "../testing";
import { livePreview } from "./index";
import { renderMermaid, sanitizeSvg, svgFromString } from "./mermaid";
import { MermaidWidget } from "./mermaid-widget";

// jsdom has no SVG layout; mermaid measures text, so give it deterministic boxes.
beforeAll(() => {
  const proto = SVGElement.prototype as unknown as Record<string, unknown>;
  proto.getBBox = () => ({ x: 0, y: 0, width: 80, height: 20 });
  proto.getComputedTextLength = () => 80;
  (window as unknown as Record<string, unknown>).SVGElement = SVGElement;
});

let view: EditorView | null = null;
afterEach(() => {
  view?.destroy();
  view = null;
});
function open(text: string, cursor = 0): EditorView {
  view = makeView(text, { extensions: baseExtensions({ markdownExtensions, extra: [livePreview()] }), selection: { anchor: cursor } });
  return view;
}
const widgets = (v: EditorView) => decoSnapshot(v).filter((d) => d.kind === "replace" && d.widget === "MermaidWidget");

const VALID = "graph TD\n  A[Start] --> B[End]";
const DOC = "intro\n\n```mermaid\n" + VALID + "\n```\n\nafter";

describe("mermaid fence detection", () => {
  it("a ```mermaid fence becomes a block replace when the cursor is away", () => {
    const v = open(DOC, 0);
    const w = widgets(v);
    expect(w).toHaveLength(1);
    expect(w[0].block).toBe(true);
    // no code-line decorations under the rendered diagram
    expect(decoSnapshot(v).filter((d) => d.cls?.includes("cm-codeblock"))).toHaveLength(0);
  });
  it("touching the fence reveals ordinary code lines", () => {
    const v = open(DOC, 12);
    expect(widgets(v)).toHaveLength(0);
    expect(decoSnapshot(v).filter((d) => d.cls?.includes("cm-codeblock")).length).toBeGreaterThan(2);
  });
  it("reading view keeps the diagram rendered even with the cursor inside", () => {
    view = makeView(DOC, {
      extensions: baseExtensions({ markdownExtensions, extra: [livePreview(), markersAlwaysHidden.of(true)] }),
      selection: { anchor: 12 },
    });
    expect(widgets(view)).toHaveLength(1);
  });
  it("other info strings stay code", () => {
    for (const info of ["js", "mermaid-js", "Mermaid", "mermaid foo", ""]) {
      view?.destroy();
      const v = open("a\n\n```" + info + "\nx\n```\n\nb", 0);
      expect(widgets(v), info).toHaveLength(0);
    }
  });
  it("an unclosed mermaid fence stays code", () => {
    expect(widgets(open("a\n\n```mermaid\ngraph TD\n", 0))).toHaveLength(0);
  });
  it("is atomic and leaves the document untouched", () => {
    const v = open(DOC, 0);
    expect(v.state.doc.toString()).toBe(DOC);
    selectAt(v, 0);
    expect(widgets(v)).toHaveLength(1);
  });
  it("MermaidWidget.eq compares the code", () => {
    expect(new MermaidWidget("a").eq(new MermaidWidget("a"))).toBe(true);
    expect(new MermaidWidget("a").eq(new MermaidWidget("b"))).toBe(false);
  });
});

describe("mermaid rendering", () => {
  it("renders a valid diagram to an <svg>", async () => {
    const svg = await renderMermaid(VALID);
    expect(svg.localName).toBe("svg");
    expect(svg.textContent).toContain("Start");
    expect(document.body.querySelector("[id^='dlattice-mermaid'], [id^='lattice-mermaid']")).toBeNull();
  }, 30000);

  it("rejects an invalid diagram (callers fall back to code)", async () => {
    await expect(renderMermaid("this is ((( not a diagram")).rejects.toBeTruthy();
  }, 30000);

  it("the widget shows an svg for valid source", async () => {
    const v = open(DOC, 0);
    v.dom.ownerDocument.body.appendChild(v.dom);
    const host = v.dom.querySelector(".cm-mermaid") as HTMLElement;
    await expect.poll(() => host.getAttribute("data-state"), { timeout: 20000 }).toBe("ready");
    expect(host.querySelector("svg")).not.toBeNull();
    v.dom.remove();
  }, 30000);

  it("the widget falls back to the raw code block for invalid source", async () => {
    const bad = "```mermaid\nnot ((( valid\n```\n\nz";
    const v = open("a\n\n" + bad, 0);
    v.dom.ownerDocument.body.appendChild(v.dom);
    const host = v.dom.querySelector(".cm-mermaid") as HTMLElement;
    await expect.poll(() => host.getAttribute("data-state"), { timeout: 20000 }).toBe("error");
    expect(host.querySelector("svg")).toBeNull();
    expect(host.querySelector("pre code")?.textContent).toBe("not ((( valid");
    v.dom.remove();
  }, 30000);
});

describe("svg sanitizing", () => {
  it("drops scripts, foreignObject, handlers and external references", () => {
    const el = svgFromString(
      '<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" onload="x()">' +
        "<script>alert(1)</script><foreignObject><div>hi</div></foreignObject>" +
        '<a xlink:href="http://evil.example"><text>l</text></a>' +
        '<image href="http://evil.example/a.png"/>' +
        '<use xlink:href="http://evil.example/s.svg#a"/><use href="#ok"/>' +
        '<rect onclick="x()" fill="url(http://evil.example/p)" width="1" height="1"/>' +
        "<style>@import url(http://evil.example/a.css); .a{background:url(http://evil.example/b.png)} .b{fill:url(#g)}</style>" +
        "</svg>",
    );
    const xml = new XMLSerializer().serializeToString(el);
    expect(xml).not.toMatch(/script|foreignObject|onload|onclick|evil\.example|<image|<a /i);
    expect(xml).toContain('href="#ok"');
    expect(xml).toContain("url(#g)");
  });
  it("rejects non-svg and malformed input", () => {
    expect(() => svgFromString("<html/>")).toThrow();
    expect(() => svgFromString("<svg><g></svg>")).toThrow();
  });
  it("sanitizeSvg is idempotent", () => {
    const el = svgFromString('<svg xmlns="http://www.w3.org/2000/svg"><rect onclick="x()"/></svg>');
    const before = new XMLSerializer().serializeToString(el);
    sanitizeSvg(el);
    expect(new XMLSerializer().serializeToString(el)).toBe(before);
  });
});
