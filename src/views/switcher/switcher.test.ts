import { afterEach, describe, expect, it } from "vitest";
import { flushSync, mount, tick, unmount } from "svelte";
import { FakeBackend } from "../../model/testing-backend";
import { createServices } from "../../app/services";
import { uiBus } from "../../app/ui-bus";
import QuickSwitcher from "./QuickSwitcher.svelte";
import { aliasesOf, canCreate, createSwitcher, type SwitcherNote } from "./switcher-model";

const note = (path: string, aliases: string[] = []): SwitcherNote => ({
  path,
  basename: path.slice(path.lastIndexOf("/") + 1).replace(/\.md$/, ""),
  aliases,
});

const NOTES = [
  note("Alpha.md"),
  note("Beta.md", ["Second letter"]),
  note("Projects/Roadmap.md"),
  note("Projects/Gamma.md"),
  note("Archive/Gamma.md"),
  note("Meeting notes.md"),
];

const ids = (s: ReturnType<typeof createSwitcher>, q: string) => s.items(q).map((i) => i.path);

describe("switcher-model", () => {
  it("exact prefix beats a looser fuzzy match", () => {
    const s = createSwitcher([note("Planning review.md"), note("Plan.md"), note("Pale lantern.md")], [], null);
    expect(ids(s, "plan")[0]).toBe("Plan.md");
  });

  it("matches on the path", () => {
    const s = createSwitcher(NOTES, [], null);
    expect(ids(s, "projects/road")).toContain("Projects/Roadmap.md");
  });

  it("path-only matches rank below a name match", () => {
    const s = createSwitcher([note("Notes/Zebra.md"), note("Alpha notes.md")], [], null);
    expect(ids(s, "notes")[0]).toBe("Alpha notes.md");
    expect(ids(s, "notes")).toContain("Notes/Zebra.md");
  });

  it("matches frontmatter aliases and shows them as alias entries", () => {
    const s = createSwitcher(NOTES, [], null);
    const hit = s.items("second letter")[0]!;
    expect(hit.path).toBe("Beta.md");
    expect(hit.isAlias).toBe(true);
    expect(hit.label).toBe("Second letter");
    expect(hit.basename).toBe("Beta");
  });

  it("tolerates skipped letters (fuzzy subsequence)", () => {
    const s = createSwitcher(NOTES, [], null);
    expect(ids(s, "mtgnts")[0]).toBe("Meeting notes.md");
    expect(ids(s, "rdmp")[0]).toBe("Projects/Roadmap.md");
  });

  it("empty query lists recents first (minus the active file), then the rest alphabetically", () => {
    const s = createSwitcher(NOTES, ["Meeting notes.md", "Alpha.md", "Gone.md"], "Alpha.md");
    const out = ids(s, "");
    expect(out.slice(0, 1)).toEqual(["Meeting notes.md"]);
    expect(out).not.toContain("Alpha.md");
    expect(out).not.toContain("Gone.md");
    expect(out.slice(1)).toEqual(["Beta.md", "Archive/Gamma.md", "Projects/Gamma.md", "Projects/Roadmap.md"].filter((p) => out.includes(p)));
    expect(s.items("").every((i) => !i.create)).toBe(true);
  });

  it("offers Create only when nothing has that exact name", () => {
    const s = createSwitcher(NOTES, [], null);
    expect(s.items("brand new").at(-1)).toMatchObject({ create: true, label: "brand new" });
    expect(s.items("alpha").some((i) => i.create)).toBe(false);
    expect(s.items("").some((i) => i.create)).toBe(false);
    expect(canCreate("Alpha", NOTES)).toBe(false);
    expect(canCreate("  ", NOTES)).toBe(false);
  });

  it("never offers Create for unsafe names", () => {
    expect(canCreate("../escape", NOTES)).toBe(false);
    expect(canCreate("/abs", NOTES)).toBe(false);
    expect(canCreate("a\\b", NOTES)).toBe(false);
    expect(canCreate("bad\u0001name", NOTES)).toBe(false);
  });

  it("highlight segments rejoin to the label and mark the matched letters", () => {
    const s = createSwitcher(NOTES, [], null);
    const hit = s.items("alp")[0]!;
    expect(hit.nameSegments.map((x) => x.text).join("")).toBe("Alpha");
    expect(hit.nameSegments[0]).toEqual({ text: "Alp", match: true });
  });

  it("duplicate basenames keep their parent folder to disambiguate", () => {
    const s = createSwitcher(NOTES, [], null);
    const gammas = s.items("gamma").filter((i) => i.basename === "Gamma");
    expect(gammas.map((g) => g.folder).sort()).toEqual(["Archive", "Projects"]);
  });

  it("limits the results", () => {
    const many = Array.from({ length: 200 }, (_, i) => note(`n${i}.md`));
    expect(createSwitcher(many, [], null).items("n").filter((i) => !i.create).length).toBe(50);
  });

  it("aliasesOf accepts string, comma string and list, and ignores junk", () => {
    expect(aliasesOf({ aliases: ["A", " B ", 3, null] })).toEqual(["A", "B", "3"]);
    expect(aliasesOf({ alias: "X, Y" })).toEqual(["X", "Y"]);
    expect(aliasesOf({ aliases: { no: 1 } })).toEqual([]);
    expect(aliasesOf(null)).toEqual([]);
  });
});

let app: ReturnType<typeof mount> | undefined;
afterEach(() => {
  if (app) unmount(app);
  app = undefined;
  document.body.replaceChildren();
});
async function settle() {
  for (let i = 0; i < 8; i++) await tick();
  flushSync();
  await new Promise((r) => setTimeout(r, 5));
}

describe("QuickSwitcher component", () => {
  async function open(files: Record<string, string>) {
    const services = createServices(new FakeBackend(files));
    await services.vault.start();
    app = mount(QuickSwitcher, { target: document.body, props: { services } });
    await settle();
    uiBus.trigger("openSwitcher");
    await settle();
    return services;
  }
  const input = () => document.querySelector<HTMLInputElement>('[data-testid="switcher-input"]')!;
  const type = async (v: string) => {
    input().value = v;
    input().dispatchEvent(new Event("input", { bubbles: true }));
    await settle();
  };
  const key = async (k: string, init: KeyboardEventInit = {}) => {
    input().dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true, ...init }));
    await settle();
  };
  const rows = () => [...document.querySelectorAll<HTMLElement>('[data-testid="switcher-item"]')];

  it("subscribes to the switcher event (so the command becomes available)", async () => {
    await open({ "A.md": "" });
    expect(uiBus.listenerCount("openSwitcher")).toBeGreaterThan(0);
    expect(document.activeElement).toBe(input());
    expect(rows().length).toBe(1);
  });

  it("Enter opens the selected note in the current tab", async () => {
    const s = await open({ "Alpha.md": "a", "Beta.md": "b" });
    await type("beta");
    await key("Enter");
    expect(s.workspace.getActiveFile()?.path).toBe("Beta.md");
    expect(s.workspace.getLeaves().length).toBe(1);
    expect(document.querySelector('[role="dialog"]')).toBeNull();
  });

  it("Mod+Enter opens in a new tab", async () => {
    const s = await open({ "Alpha.md": "a", "Beta.md": "b" });
    const alpha = s.vault.getFileByPath("Alpha.md")!;
    await s.workspace.openFile(alpha);
    uiBus.trigger("openSwitcher");
    await settle();
    await type("beta");
    await key("Enter", { metaKey: true });
    expect(s.workspace.getLeaves().length).toBe(2);
    expect(s.workspace.getActiveFile()?.path).toBe("Beta.md");
  });

  it("Shift+Enter creates a missing note without overwriting anything", async () => {
    const s = await open({ "Alpha.md": "a" });
    await type("Fresh idea");
    expect(rows().at(-1)!.textContent).toContain('Create "Fresh idea"');
    await key("Enter", { shiftKey: true });
    expect(s.vault.getFileByPath("Fresh idea.md")).not.toBeNull();
    expect(s.workspace.getActiveFile()?.path).toBe("Fresh idea.md");
    expect(s.vault.getFileByPath("Alpha.md")).not.toBeNull();
  });

  it("Shift+Enter does nothing for an existing name or a traversal name", async () => {
    const s = await open({ "Alpha.md": "a" });
    await type("alpha");
    await key("Enter", { shiftKey: true });
    expect(s.vault.getMarkdownFiles().length).toBe(1);
    expect(document.querySelector('[role="dialog"]')).not.toBeNull();
    await type("../evil");
    await key("Enter", { shiftKey: true });
    expect(s.vault.getMarkdownFiles().length).toBe(1);
  });

  it("arrow keys move the selection and Escape closes", async () => {
    await open({ "A.md": "", "B.md": "" });
    await key("ArrowDown");
    expect(rows()[1]!.getAttribute("aria-selected")).toBe("true");
    document.querySelector('[role="dialog"]')!.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    await settle();
    expect(document.querySelector('[role="dialog"]')).toBeNull();
  });

  it("renders note names as text, never as HTML", async () => {
    await open({ "<img src=x>.md": "" });
    expect(document.querySelector("img")).toBeNull();
    expect(document.body.textContent).toContain("<img src=x>");
  });
});
