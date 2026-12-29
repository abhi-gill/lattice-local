import { afterEach, describe, expect, it, vi } from "vitest";
import { flushSync, mount, unmount, tick } from "svelte";
import { EditorState, type Extension } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { history, undo } from "@codemirror/commands";
import Host from "./PanelTestHost.svelte";

interface HostApi {
  bump(): void;
}
interface Kv {
  get(key: string): Promise<string | null>;
  set(key: string, value: string): Promise<void>;
}

let view: EditorView | null = null;
let comp: ReturnType<typeof mount> | null = null;

function open(text: string, kv?: Kv, opts: { crlf?: boolean; readOnly?: boolean } = {}) {
  const exts: Extension[] = [history()];
  if (opts.crlf) exts.push(EditorState.lineSeparator.of("\r\n"));
  if (opts.readOnly) exts.push(EditorState.readOnly.of(true));
  const v = new EditorView({
    state: EditorState.create({ doc: text, extensions: exts }),
    parent: document.body.appendChild(document.createElement("div")),
  });
  view = v;
  const target = document.body.appendChild(document.createElement("div"));
  const c = mount(Host, { target, props: { view: v, kv } });
  comp = c;
  return { view: v, host: c as unknown as HostApi };
}

async function refresh(h: HostApi) {
  h.bump();
  await tick();
  flushSync();
}

const q = (sel: string) => document.querySelector(sel) as HTMLElement | null;
const row = (key: string) => document.querySelector(`[data-key="${key}"]`) as HTMLElement;

async function commitText(h: HostApi, key: string, value: string) {
  const el = row(key).querySelector("input") as HTMLInputElement;
  el.value = value;
  el.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
  await refresh(h);
}

async function addViaForm(h: HostApi, name: string) {
  const key = q('[data-testid="property-new-key"]') as HTMLInputElement;
  key.value = name;
  key.dispatchEvent(new Event("input", { bubbles: true }));
  await tick();
  flushSync();
  (q('[data-testid="property-add"]') as HTMLButtonElement).click();
  await refresh(h);
}

afterEach(() => {
  if (comp) unmount(comp);
  view?.destroy();
  comp = null;
  view = null;
  document.body.replaceChildren();
});

describe("PropertiesPanel", () => {
  const FM = "---\ntype: meeting   # why\ntags: [a, b]\ncount: 3\ndone: false\nwhen: 2024-01-02\nz:\n---\nbody\n";

  it("renders typed rows", async () => {
    const { host } = open(FM);
    await refresh(host);
    expect((row("type").querySelector("input") as HTMLInputElement).value).toBe("meeting");
    expect((row("count").querySelector("input") as HTMLInputElement).type).toBe("number");
    expect((row("done").querySelector("input") as HTMLInputElement).type).toBe("checkbox");
    expect(row("tags").querySelectorAll(".lattice-chip").length).toBe(2);
    expect((row("when").querySelector("input") as HTMLInputElement).value).toBe("2024-01-02");
  });

  it("editing a text row changes only that value", async () => {
    const { view: v, host } = open(FM);
    await refresh(host);
    await commitText(host, "type", "call");
    expect(v.state.sliceDoc()).toBe(FM.replace("type: meeting", "type: call"));
  });

  it("number and checkbox rows commit typed values", async () => {
    const { view: v, host } = open(FM);
    await refresh(host);
    await commitText(host, "count", "7");
    const cb = row("done").querySelector("input") as HTMLInputElement;
    cb.checked = true;
    cb.dispatchEvent(new Event("change", { bubbles: true }));
    await refresh(host);
    expect(v.state.sliceDoc()).toBe(FM.replace("count: 3", "count: 7").replace("done: false", "done: true"));
  });

  it("list chips add and remove keep flow style", async () => {
    const { view: v, host } = open(FM);
    await refresh(host);
    await commitText(host, "tags", "#c");
    expect(v.state.sliceDoc()).toContain("tags: [a, b, c]");
    (row("tags").querySelector(".lattice-chip button") as HTMLButtonElement).click();
    await refresh(host);
    expect(v.state.sliceDoc()).toContain("tags: [b, c]");
  });

  it("add property inserts before the closing fence with the document line break", async () => {
    const { view: v, host } = open("---\r\na: 1\r\n---\r\nbody", undefined, { crlf: true });
    await refresh(host);
    await addViaForm(host, "b");
    expect(v.state.sliceDoc()).toBe('---\r\na: 1\r\nb: ""\r\n---\r\nbody');
  });

  it("delete removes only that property", async () => {
    const { view: v, host } = open(FM);
    await refresh(host);
    (row("count").querySelector(".lattice-property-delete") as HTMLButtonElement).click();
    await refresh(host);
    expect(v.state.sliceDoc()).toBe(FM.replace("count: 3\n", ""));
  });

  it("undo restores the exact pre-edit document", async () => {
    const { view: v, host } = open(FM);
    await refresh(host);
    await commitText(host, "type", "call");
    expect(v.state.sliceDoc()).not.toBe(FM);
    undo(v);
    expect(v.state.sliceDoc()).toBe(FM);
  });

  it("invalid frontmatter shows a chip, disables widgets, and never edits", async () => {
    const bad = "---\nby: {{AGENT_SLUG}}/opus\n---\nbody\n";
    const { view: v, host } = open(bad);
    await refresh(host);
    expect(q('[data-testid="properties-error"]')?.textContent).toContain("Invalid YAML");
    expect((q('[data-testid="property-new-key"]') as HTMLInputElement).disabled).toBe(true);
    expect((q('[data-testid="property-add"]') as HTMLButtonElement).disabled).toBe(true);
    (q('[data-testid="properties-edit-source"]') as HTMLButtonElement).click();
    expect(v.state.sliceDoc()).toBe(bad);
  });

  it("read-only buffers disable the widgets", async () => {
    const { host } = open(FM, undefined, { readOnly: true });
    await refresh(host);
    expect((row("type").querySelector("input") as HTMLInputElement).disabled).toBe(true);
  });

  it("follows source edits", async () => {
    const { view: v, host } = open(FM);
    await refresh(host);
    const l = v.state.doc.line(2);
    v.dispatch({ changes: { from: l.from, to: l.to, insert: "type: other" } });
    await refresh(host);
    expect((row("type").querySelector("input") as HTMLInputElement).value).toBe("other");
  });

  it("collapse state is remembered in the kv store", async () => {
    const kv = { get: vi.fn().mockResolvedValue(null), set: vi.fn().mockResolvedValue(undefined) };
    const { host } = open(FM, kv);
    await refresh(host);
    (q('[data-testid="properties-toggle"]') as HTMLButtonElement).click();
    await tick();
    flushSync();
    expect(kv.set).toHaveBeenCalledWith("ui:properties-collapsed", "1");
    expect(q('[data-key="type"]')).toBeNull();
  });

  it("no frontmatter offers only the add row; adding creates the block", async () => {
    const { view: v, host } = open("body");
    await refresh(host);
    await addViaForm(host, "a");
    expect(v.state.sliceDoc()).toBe('---\na: ""\n---\nbody');
  });
});
