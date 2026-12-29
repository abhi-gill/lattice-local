import { afterEach, describe, expect, it, vi } from "vitest";
import { flushSync, mount, tick, unmount } from "svelte";
import { createServices, type Services } from "../../app/services";
import { registerBookmarkCommands } from "../../app/builtin-commands";
import { FakeBackend } from "../../model/testing-backend";
import type { IndexBackend } from "../../model/MetadataCache";
import BookmarksView from "./BookmarksView.svelte";

let app: ReturnType<typeof mount> | undefined;
afterEach(() => {
  if (app) unmount(app);
  app = undefined;
  document.body.replaceChildren();
});

const settle = async () => {
  for (let i = 0; i < 6; i++) await tick();
  flushSync();
};

const idx: IndexBackend = {
  snapshot: async () => ({ done: true, total: 0 }) as never,
  onChunk: async () => () => undefined,
  onChanged: async () => () => undefined,
} as never;

async function render(stored: string, files: Record<string, string> = { "a.md": "x", "dir/b.md": "y" }) {
  let text = stored;
  const store = { load: vi.fn(async () => text), save: vi.fn(async (j: string) => void (text = j)) };
  const services: Services = createServices(new FakeBackend(files), undefined, idx, store);
  await services.vault.load();
  app = mount(BookmarksView, { target: document.body, props: { services, vaultId: "v", state: { get: async () => null, set: async () => undefined } } });
  await settle();
  return { services, store, get saved() { return text; } };
}

const q = (sel: string) => document.querySelector<HTMLElement>(sel);
const all = (sel: string) => [...document.querySelectorAll<HTMLElement>(sel)];
const items = () => all('[data-testid="bookmark-item"]');

describe("BookmarksView", () => {
  it("shows an empty state", async () => {
    await render('{"items":[]}');
    expect(document.body.textContent).toContain("No bookmarks yet");
  });

  it("lists files and groups, titles fall back to the file name", async () => {
    await render('{"items":[{"type":"file","path":"a.md"},{"type":"group","title":"G","items":[{"type":"file","path":"dir/b.md","title":"Bee"}]}]}');
    expect(items().map((i) => i.dataset.type)).toEqual(["file", "group", "file"]);
    expect(all('[data-testid="bookmark-open"]').map((e) => e.textContent?.trim())).toEqual(["a", "Bee"]);
  });

  it("clicking a bookmark opens the note", async () => {
    const { services } = await render('{"items":[{"type":"file","path":"a.md"}]}');
    q('[data-testid="bookmark-open"]')!.click();
    await settle();
    expect(services.workspace.getActiveFile()?.path).toBe("a.md");
  });

  it("Mod+click opens in a new tab", async () => {
    const { services } = await render('{"items":[{"type":"file","path":"a.md"},{"type":"file","path":"dir/b.md"}]}');
    const [a, b] = all('[data-testid="bookmark-open"]');
    a.click();
    await settle();
    b.dispatchEvent(new MouseEvent("click", { bubbles: true, ctrlKey: true }));
    await settle();
    expect(services.workspace.activeTabs.children.length).toBe(2);
  });

  it("remove button deletes the bookmark and saves", async () => {
    const { services } = await render('{"items":[{"type":"file","path":"a.md"}]}');
    q('[data-testid="bookmark-remove"]')!.click();
    await settle();
    expect(services.bookmarks.isBookmarked("a.md")).toBe(false);
    expect(document.body.textContent).toContain("No bookmarks yet");
  });

  it("New group creates a group in rename mode; Enter commits the title", async () => {
    const { services } = await render('{"items":[]}');
    q('[data-testid="bookmark-new-group"]')!.click();
    await settle();
    const input = q('[data-testid="bookmark-rename"]') as HTMLInputElement;
    expect(input).not.toBeNull();
    input.value = "Work";
    input.dispatchEvent(new Event("input", { bubbles: true }));
    input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    await settle();
    expect(services.bookmarks.list()[0].title).toBe("Work");
  });

  it("group collapse hides children", async () => {
    await render('{"items":[{"type":"group","title":"G","items":[{"type":"file","path":"a.md"}]}]}');
    expect(items()).toHaveLength(2);
    q('[data-testid="bookmark-group"]')!.click();
    await settle();
    expect(items()).toHaveLength(1);
  });

  it("move menu moves a file into a group", async () => {
    const { services } = await render('{"items":[{"type":"group","title":"G","items":[]},{"type":"file","path":"a.md"}]}');
    all('[data-testid="bookmark-move"]')[1].click();
    await settle();
    const target = all('[data-testid="bookmark-move-menu"] button').find((b) => b.textContent === "G")!;
    target.click();
    await settle();
    expect(services.bookmarks.list()).toHaveLength(1);
    expect(services.bookmarks.list()[0].items).toHaveLength(1);
  });

  it("missing files are dimmed with a badge but kept, and do not open", async () => {
    const { services } = await render('{"items":[{"type":"file","path":"gone.md"}]}');
    expect(q(".lattice-bookmark.missing")).not.toBeNull();
    expect(document.body.textContent).toContain("missing");
    q('[data-testid="bookmark-open"]')!.click();
    await settle();
    expect(services.workspace.getActiveFile()).toBeNull();
    expect(services.bookmarks.isBookmarked("gone.md")).toBe(true);
  });

  it("renders hostile titles as text, not HTML", async () => {
    await render('{"items":[{"type":"file","path":"a.md","title":"<img src=x onerror=alert(1)>"}]}');
    expect(q("img")).toBeNull();
    expect(q('[data-testid="bookmark-open"]')!.textContent).toContain("<img");
  });
});

describe("bookmark commands", () => {
  it("bookmark-current-file toggles and the label follows; unavailable without an active file", async () => {
    const r = await render('{"items":[]}');
    registerBookmarkCommands(r.services);
    const cmd = r.services.commands.findCommand("bookmarks:bookmark-current-file")!;
    expect(cmd.checkCallback!(true)).toBe(false);
    await r.services.workspace.openFile(r.services.vault.getFileByPath("a.md")!);
    expect(cmd.checkCallback!(true)).toBe(true);
    expect(cmd.name).toBe("Bookmark current file");
    cmd.checkCallback!(false);
    await settle();
    expect(r.services.bookmarks.isBookmarked("a.md")).toBe(true);
    expect(cmd.name).toBe("Remove bookmark from current file");
    cmd.checkCallback!(false);
    await settle();
    expect(r.services.bookmarks.isBookmarked("a.md")).toBe(false);
  });
});
