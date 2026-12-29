import { afterEach, describe, expect, it, vi } from "vitest";
import { flushSync, mount, tick, unmount } from "svelte";
import BoardView from "./BoardView.svelte";
import { buildBoardModel, type BoardModel } from "./pm/pm-model";
import { loadAgentFixture } from "./testing/fixture-vault";

const model = (): BoardModel =>
  buildBoardModel(
    Object.entries(loadAgentFixture())
      .filter(([p]) => p.endsWith(".md"))
      .map(([path, text]) => ({ path, text })),
    { today: new Date(2026, 9, 25) },
  );

let app: ReturnType<typeof mount> | undefined;
const openPath = vi.fn();

async function render(entry: unknown) {
  const store = { get: () => entry, refresh: vi.fn() };
  app = mount(BoardView, { target: document.body, props: { services: {} as never, store: store as never, openPath } });
  await tick();
  flushSync();
}
const q = (id: string) => document.querySelector(`[data-testid="${id}"]`) as HTMLElement | null;

afterEach(() => {
  if (app) unmount(app);
  app = undefined;
  document.body.replaceChildren();
  openPath.mockReset();
});

describe("BoardView", () => {
  it("renders projects, columns and tickets as literal text", async () => {
    await render({ status: "ready", data: model(), updating: false });
    expect(document.body.textContent).toContain("Alpha Board");
    expect(q("board-col-other")?.textContent).toContain("T-006");
    expect(q("ticket-T-010")?.textContent).toContain("<img src=x onerror=alert(1)>");
    expect(document.querySelector("img")).toBeNull();
    expect(document.querySelector("script")).toBeNull();
  });
  it("shows badges, gate and log tail", async () => {
    await render({ status: "ready", data: model(), updating: false });
    expect(q("ticket-T-003")?.textContent).toContain("blocked");
    expect(q("ticket-T-004")?.textContent).toContain("gated");
    expect(q("gate-T-004")?.textContent).toBe("Waiting on synthetic vendor");
    expect(q("ticket-T-005")?.textContent).toContain("delegated");
    expect(q("log-T-005")?.textContent?.length).toBe(500);
    expect(q("ticket-T-008")?.textContent).toContain("unknown dependency");
    expect(q("ticket-T-007")?.textContent).toContain("milestone");
    expect(document.body.textContent).toContain("overdue");
    expect(document.body.textContent).toContain("duplicate id");
  });
  it("shows neutral empty states", async () => {
    await render({ status: "ready", data: { projects: [], warnings: [], errorRows: [] }, updating: false });
    expect(document.body.textContent).toContain("No PM boards found. The agent creates them with plan_to_tickets.");
    unmount(app!);
    document.body.replaceChildren();
    await render({ status: "ready", data: model(), updating: false });
    expect(document.body.textContent).toContain("No tickets yet");
  });
  it("opens the note on click and lists problems", async () => {
    await render({ status: "ready", data: model(), updating: false });
    q("ticket-T-001")!.click();
    expect(openPath).toHaveBeenCalledWith("PM/Alpha Board/_tasks/t-001-bootstrap-repo.md");
    expect(q("board-problems")?.textContent).toContain("PM/Alpha Board/_tasks/malformed.md");
    expect(q("board-problems")?.textContent).toContain("duplicate id");
  });
  it("shows loading and updating states", async () => {
    await render({ status: "loading", updating: false });
    expect(q("board-status")?.textContent).toBe("Loading...");
    unmount(app!);
    document.body.replaceChildren();
    await render({ status: "ready", data: model(), updating: true });
    expect(q("board-status")?.textContent).toBe("Updating...");
    expect(document.body.textContent).toContain("Alpha Board");
  });
});
