import { test, expect, type Page } from "@playwright/test";

// BRAIN-04/05/06 in WebKit: search and recall tabs over streamed fan-out, against the mock backend.
// Three seeded brains; "gbrain" is the active one (enabled brains sort by name, case-insensitive).
async function setup(page: Page, behaviors: Record<string, string> = {}) {
  await page.addInitScript((b) => {
    window.__SEED__ = [{ path: "A.md", text: "x\n" }];
    window.__BRAINS__ = [
      { name: "gbrain", preset: "gbrain", health: "connected", behavior: b.gbrain },
      { name: "Notes", preset: "gbrain", health: "connected", behavior: b.Notes },
      { name: "Work", preset: "gbrain", health: "connected", behavior: b.Work },
    ] as never;
  }, behaviors);
  await page.goto("/harness.html");
  await page.getByRole("button", { name: "Open vault" }).click();
  await expect(page.getByRole("treeitem", { name: "A.md", exact: true })).toBeVisible();
  await page.getByRole("tab", { name: "Brain", exact: true }).click();
  return page.getByTestId("brain-panel");
}

async function ask(panel: ReturnType<Page["getByTestId"]>, kind: "search" | "recall", text: string) {
  await panel.getByTestId(`brain-${kind}-input`).fill(text);
  await panel.getByTestId(`brain-${kind}-submit`).click();
}

test("single brain search shows only that brain's badges", async ({ page }) => {
  const panel = await setup(page);
  await ask(panel, "search", "cats");
  const results = panel.getByTestId("brain-search-tab").getByTestId("brain-result");
  await expect(results).toHaveCount(3);
  await expect(results.getByTestId("brain-badge")).toHaveText(["gbrain", "gbrain", "gbrain"]);
  await expect(panel.getByTestId("brain-searching-in")).toHaveText("Searching in: gbrain");
});

test("fan-out across two selected brains attributes rows and de-duplicates the shared uri", async ({ page }) => {
  const panel = await setup(page);
  await panel.getByLabel("Selected brains").check();
  const boxes = panel.getByTestId("brain-scope-brain");
  await expect(boxes).toHaveCount(3);
  await boxes.nth(1).check(); // Notes (list order: gbrain, Notes, Work)
  await ask(panel, "search", "cats");
  const tab = panel.getByTestId("brain-search-tab");
  await expect(tab.getByTestId("brain-searching-in")).toHaveText("Searching in: gbrain, Notes");
  await expect(tab.getByTestId("brain-result")).toHaveCount(5);
  const badges = await tab.getByTestId("brain-badge").allTextContents();
  expect(new Set(badges)).toEqual(new Set(["gbrain", "Notes"]));
  const shared = tab.getByTestId("brain-result").filter({ hasText: "Shared doc" });
  await expect(shared).toHaveCount(1);
  await expect(shared.getByTestId("brain-also")).toContainText("also in");
});

test("a failing brain shows its error chip and the other brain's rows remain", async ({ page }) => {
  const panel = await setup(page, { Notes: "error" });
  await panel.getByLabel("Selected brains").check();
  await panel.getByTestId("brain-scope-brain").nth(1).check();
  await ask(panel, "search", "cats");
  const tab = panel.getByTestId("brain-search-tab");
  await expect(tab.getByTestId("brain-run-chip").filter({ hasText: "Notes" })).toContainText("error");
  await expect(tab.getByTestId("brain-run-chip").filter({ hasText: "gbrain" })).toContainText("ok");
  await expect(tab.getByTestId("brain-result")).toHaveCount(3);
  await expect(tab.getByTestId("brain-badge")).toHaveText(["gbrain", "gbrain", "gbrain"]);
});

test("cancel stops a slow search", async ({ page }) => {
  const panel = await setup(page, { gbrain: "slow" });
  await ask(panel, "search", "cats");
  const tab = panel.getByTestId("brain-search-tab");
  await expect(tab.getByTestId("brain-search-cancel")).toBeVisible();
  await tab.getByTestId("brain-search-cancel").click();
  await expect(tab.getByTestId("brain-search-cancel")).toHaveCount(0);
  await expect(tab.getByTestId("brain-run-chip")).toHaveText("gbrain: cancelled");
});

test("recall tab streams recall rows, separate from search", async ({ page }) => {
  const panel = await setup(page);
  await panel.getByTestId("brain-subtab-recall").click();
  await ask(panel, "recall", "cats");
  const tab = panel.getByTestId("brain-recall-tab");
  await expect(tab.getByTestId("brain-result-title")).toHaveText(["gbrain fact 1", "gbrain fact 2"]);
  await expect(panel.getByTestId("brain-search-tab").getByTestId("brain-result")).toHaveCount(0);
});

test("hostile result text is inert", async ({ page }) => {
  const panel = await setup(page);
  await ask(panel, "search", "<img src=x onerror=window.__pwn=1>");
  await expect(panel.getByTestId("brain-result")).toHaveCount(3);
  await expect(panel.locator("img")).toHaveCount(0);
  expect(await page.evaluate(() => (window as unknown as { __pwn?: number }).__pwn)).toBeUndefined();
});
