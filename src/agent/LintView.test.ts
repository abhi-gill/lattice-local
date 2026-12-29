import { afterEach, describe, expect, it, vi } from "vitest";
import { flushSync, mount, tick, unmount } from "svelte";
import LintView from "./LintView.svelte";
import { AgentStore } from "./store.svelte";
import { lintSource, type LintState } from "./okf/lint-source";
import type { Diagnostic, LintResult } from "./okf/lint";

let app: ReturnType<typeof mount> | undefined;
const openPath = vi.fn();

function diag(i: number, over: Partial<Diagnostic> = {}): Diagnostic {
  return { ruleId: "rule-x", severity: "warning", message: `m${i}`, filePath: `f${i}.md`, line: 2, column: 3, ...over };
}
function result(diagnostics: Diagnostic[], over: Partial<LintResult> = {}): LintResult {
  const errorCount = diagnostics.filter((d) => d.severity === "error").length;
  return {
    diagnostics,
    errorCount,
    warningCount: diagnostics.length - errorCount,
    version: { requested: null, declared: false, supported: false, resolved: "0.2" } as never,
    files: 4,
    excluded: 2,
    ...over,
  };
}

async function render(state: LintState | undefined, vaultFiles: Record<string, string> = {}) {
  const vault = {
    on: () => ({}),
    offref: () => {},
    rawRead: async (p: string) => {
      if (!(p in vaultFiles)) throw new Error("nf");
      return { text: vaultFiles[p] };
    },
    getFiles: () => Object.keys(vaultFiles).map((path) => ({ path })),
  };
  const store = new AgentStore(vault as never);
  store.attach(lintSource);
  if (state) store.set("lint", state);
  app = mount(LintView, { target: document.body, props: { services: { vault } as never, store, openPath } });
  await tick();
  flushSync();
  return store;
}
const q = (id: string) => document.querySelector(`[data-testid="${id}"]`) as HTMLElement | null;
const qa = (id: string) => [...document.querySelectorAll(`[data-testid="${id}"]`)] as HTMLElement[];
const ran = (r: LintResult, over: Partial<LintState> = {}): LintState => ({ result: r, ranAt: 1, stale: false, ...over });

afterEach(() => {
  if (app) unmount(app);
  app = undefined;
  document.body.replaceChildren();
  openPath.mockReset();
});

describe("LintView", () => {
  it("shows the summary, and runs lint on first display", async () => {
    await render(ran(result([diag(1, { severity: "error" }), diag(2)])));
    expect(q("lint-summary")?.textContent?.replace(/\s+/g, " ").trim()).toBe("1 error, 1 warning in 4 files (2 excluded)");
    unmount(app!);
    document.body.replaceChildren();
    const store = await render(undefined, { "a.md": "# a" });
    await vi.waitFor(() => expect(store.get<LintState>("lint")?.data?.result).toBeTruthy());
    await tick();
    expect(q("lint-summary")?.textContent).toContain("in 1");
    expect(q("lint-run")?.textContent?.trim()).toBe("Re-run");
  });

  it("groups by file, shows severity text and position, renders hostile text literally", async () => {
    const hostile = "<img src=x onerror=alert(1)><script>1</script>";
    await render(ran(result([diag(1, { message: hostile, severity: "error", line: 7, column: 1 }), diag(1, { ruleId: "r2", line: 9 }), diag(2)])));
    expect(qa("lint-file")).toHaveLength(2);
    const first = qa("lint-file")[0]!;
    expect(first.querySelectorAll("[data-testid=lint-row]")).toHaveLength(2);
    expect(first.textContent).toContain("f1.md");
    expect(first.textContent).toContain("7:1");
    expect(first.textContent).toContain("error");
    expect(first.textContent).toContain("rule-x");
    expect(document.body.textContent).toContain(hostile);
    expect(document.querySelector("img")).toBeNull();
    expect(document.querySelector("script")).toBeNull();
  });

  it("clicking a row opens the file at the 1-based line", async () => {
    await render(ran(result([diag(1, { line: 7 })])));
    q("lint-row")!.click();
    expect(openPath).toHaveBeenCalledWith("f1.md", 7);
  });

  it("shows stale indicator with Re-run, and config errors as an alert with the message", async () => {
    await render(ran(result([diag(1)]), { stale: true }));
    expect(q("lint-stale")?.textContent).toBe("Vault changed since last run");
    expect(q("lint-run")?.textContent?.trim()).toBe("Re-run");
    unmount(app!);
    document.body.replaceChildren();
    await render({ result: null, ranAt: 1, stale: false, error: "Could not parse .okflintrc.json: boom" });
    expect(document.querySelector("[role=alert]")?.textContent).toBe("Could not parse .okflintrc.json: boom");
  });

  it("windows long lists, offers Show more, and reports skipped files", async () => {
    const many = Array.from({ length: 600 }, (_, i) => diag(i));
    await render(ran(result(many, { skippedNotUtf8: 3 })));
    expect(qa("lint-row")).toHaveLength(200);
    expect(q("lint-skipped")?.textContent).toBe("3 files skipped (not UTF-8)");
    q("lint-more")!.click();
    await tick();
    expect(qa("lint-row")).toHaveLength(400);
  });

  it("has no edit action", async () => {
    await render(ran(result([diag(1)])));
    const labels = [...document.querySelectorAll("button")].map((b) => b.textContent ?? "");
    expect(labels.some((l) => /\b(fix|apply|ignore|edit)\b/i.test(l))).toBe(false);
  });
});
