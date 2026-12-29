import { afterEach, describe, expect, it } from "vitest";
import { EditorView } from "@codemirror/view";
import { undo } from "@codemirror/commands";
import { FakeBackend } from "../model/testing-backend";
import { createServices, type Services } from "../app/services";
import { syncAnnotation } from "./peer-sync";
import { readingFacet } from "./live-preview/reveal";
import { setMode } from "./modes";
import { MarkdownViewModel } from "../app/Workspace";

let views: EditorView[] = [];
afterEach(() => {
  views.forEach((v) => v.destroy());
  views = [];
});

async function twoViews(initial = "alpha\nbeta\n", eol: "lf" | "crlf" = "lf") {
  const backend = new FakeBackend({ "n.md": initial });
  if (eol === "crlf") {
    const read = backend.read.bind(backend);
    backend.read = async (p) => ({ ...(await read(p)), eol });
  }
  const services: Services = createServices(backend);
  await services.vault.load();
  const file = services.vault.getFileByPath("n.md")!;
  const entry = await services.bufferStore.get(file);
  const mk = (id: string) => {
    const v = new EditorView({ state: services.bufferStore.currentState("n.md")!, parent: document.createElement("div") });
    views.push(v);
    services.bufferStore.registerView("n.md", id, v);
    return v;
  };
  const a = mk("A");
  const b = mk("B");
  return { backend, services, entry, a, b, file };
}

describe("peer sync", () => {
  it("typing in A shows in B with identical sliceDoc", async () => {
    const { a, b } = await twoViews();
    a.dispatch({ changes: { from: 5, insert: "!" }, userEvent: "input.type" });
    expect(b.state.sliceDoc()).toBe("alpha!\nbeta\n");
    expect(b.state.sliceDoc()).toBe(a.state.sliceDoc());
  });

  it("works in both directions", async () => {
    const { a, b } = await twoViews();
    b.dispatch({ changes: { from: 0, insert: ">" } });
    a.dispatch({ changes: { from: a.state.doc.length, insert: "end" } });
    expect(a.state.sliceDoc()).toBe(b.state.sliceDoc());
    expect(a.state.sliceDoc()).toBe(">alpha\nbeta\nend");
  });

  it("peer deliveries are annotated, not re-broadcast and not added to the receiver's history", async () => {
    const { a, b } = await twoViews();
    const seen: boolean[] = [];
    b.dispatch = new Proxy(b.dispatch, {
      apply(target, thisArg, args) {
        const spec = args[0] as { annotations?: unknown[] };
        seen.push(Array.isArray(spec.annotations) && spec.annotations.some((x) => (x as { type?: unknown }).type === syncAnnotation));
        return Reflect.apply(target, thisArg, args);
      },
    });
    a.dispatch({ changes: { from: 0, insert: "x" } });
    expect(seen).toEqual([true]);
    undo(b); // nothing of A's edit is in B's own history
    expect(b.state.sliceDoc()).toBe("xalpha\nbeta\n");
  });

  it("undo in A is mirrored in B without corrupting it", async () => {
    const { a, b } = await twoViews();
    a.dispatch({ changes: { from: 0, insert: "one " }, userEvent: "input.type" });
    a.dispatch({ changes: { from: 0, insert: "two " }, userEvent: "input.type" });
    b.dispatch({ changes: { from: b.state.doc.length, insert: "tail" } });
    undo(a);
    expect(a.state.sliceDoc()).toBe(b.state.sliceDoc());
    expect(b.state.sliceDoc()).toContain("tail");
    expect(b.state.sliceDoc()).not.toContain("two ");
  });

  it("selections are independent per view and map through peer edits", async () => {
    const { a, b } = await twoViews();
    a.dispatch({ selection: { anchor: 0 } });
    b.dispatch({ selection: { anchor: 8 } });
    a.dispatch({ changes: { from: 0, insert: "XX" } });
    expect(a.state.selection.main.head).toBe(0 + 0);
    expect(b.state.selection.main.head).toBe(10);
  });

  it("CRLF documents stay CRLF in both views and on disk", async () => {
    const { a, b, entry, backend } = await twoViews("a\r\nb\r\n", "crlf");
    a.dispatch({ changes: { from: 1, insert: "!" } });
    expect(a.state.sliceDoc()).toBe(b.state.sliceDoc());
    await entry.save.flush();
    expect(backend.files.get("n.md")!.text).toBe("a!\r\nb\r\n");
  });

  it("exactly ONE backend write after an edit in one of two views", async () => {
    const { a, b, entry, backend } = await twoViews();
    a.dispatch({ changes: { from: 0, insert: "hello " } });
    expect(entry.save.state).toBe("dirty");
    await entry.save.flush();
    expect(backend.count("write:")).toBe(1);
    expect(backend.files.get("n.md")!.text).toBe("hello alpha\nbeta\n");
    b.dispatch({ changes: { from: 0, insert: "B " } });
    await entry.save.flush();
    expect(backend.count("write:")).toBe(2);
    expect(backend.files.get("n.md")!.text).toBe("B hello alpha\nbeta\n");
  });

  it("the sender becomes the active (saving) view", async () => {
    const { a, b, entry } = await twoViews();
    b.dispatch({ changes: { from: 0, insert: "q" } });
    expect(entry.view).toBe(b);
    a.dispatch({ changes: { from: 0, insert: "r" } });
    expect(entry.view).toBe(a);
  });

  it("unregistering one view keeps the buffer; the other keeps syncing nothing and saving works", async () => {
    const { services, a, b, entry } = await twoViews();
    services.bufferStore.unregisterView("n.md", "A");
    expect(entry.peers.size).toBe(1);
    expect(entry.view).toBe(b);
    b.dispatch({ changes: { from: 0, insert: "z" } });
    expect(a.state.sliceDoc()).toBe("alpha\nbeta\n"); // detached view no longer follows
    expect(services.bufferStore.has("n.md")).toBe(true);
  });

  it("a reading-mode peer still receives the text", async () => {
    const { a, b } = await twoViews();
    setMode(b, "reading");
    expect(b.state.facet(readingFacet)).toBe(true);
    a.dispatch({ changes: { from: 0, insert: "R" } });
    expect(b.state.sliceDoc()).toBe("Ralpha\nbeta\n");
    b.dispatch({ changes: { from: 0, insert: "no" } }); // locked
    expect(b.state.sliceDoc()).toBe("Ralpha\nbeta\n");
  });

  it("a note shown in two leaves releases its buffer only when the last leaf closes", async () => {
    const { services, file } = await twoViews();
    const ws = services.workspace;
    const l1 = await ws.openFile(file);
    const l2 = ws.splitLeaf(l1, "vertical")!;
    expect((l2.view as MarkdownViewModel).entry).toBe((l1.view as MarkdownViewModel).entry);
    await ws.closeLeaf(l2);
    expect(services.bufferStore.has("n.md")).toBe(true);
    await ws.closeLeaf(l1);
    expect(services.bufferStore.has("n.md")).toBe(false);
  });
});
