import { test, expect, type Page } from "@playwright/test";

// EDIT-05 reading view, EDIT-04/06 splits with same-file sync, and layout restore across a reload.
const A = "# Title\n\n**bold** text with [[Beta]]\n";
const B = "beta body\n";
const C = "gamma body\n";

test.beforeEach(async ({ page }) => {
  await page.addInitScript(
    ([a, b, c]) => {
      window.__SEED__ = [
        { path: "Alpha.md", text: a },
        { path: "Beta.md", text: b },
        { path: "Gamma.md", text: c },
      ];
      // A reload after the first launch reopens the vault, like an app restart would.
      if (sessionStorage.getItem("lattice-e2e-reopen")) window.__REOPEN__ = "/mock/vault";
    },
    [A, B, C] as const,
  );
  await page.goto("/harness.html");
});

const mem = (page: Page, p: string) => page.evaluate((x) => window.__memvault.text(x), p);
const writes = (page: Page) => page.evaluate(() => window.__memvault.writeCount());
const panes = (page: Page) => page.locator('[data-testid="pane"]');
const tabTitles = (pane: ReturnType<typeof panes>) => pane.locator('[data-testid="tab-title"]');

async function openVault(page: Page) {
  await page.getByRole("button", { name: "Open vault" }).click();
  await expect(page.getByRole("treeitem", { name: "Alpha.md", exact: true })).toBeVisible();
}

async function cursorToEnd(page: Page, nth = 0) {
  await page.locator(".cm-content").nth(nth).click();
  await page.keyboard.press("Control+End");
  await page.keyboard.press("Meta+ArrowDown");
}

test("reading view hides markers, ignores typing and never writes; toggling back restores editing", async ({ page }) => {
  await openVault(page);
  await page.getByRole("treeitem", { name: "Alpha.md", exact: true }).click();
  await expect(page.locator(".cm-content")).toBeVisible();
  await cursorToEnd(page);
  await expect(page.locator(".cm-line", { hasText: "bold" })).toHaveText("bold text with Beta");

  await page.locator('[data-testid="reading-toggle"]').click();
  await expect(page.locator('.cm-content[contenteditable="false"]')).toHaveCount(1);
  await expect(page.locator('[data-testid="mode-toggle"]')).toBeDisabled();
  // Clicking into a construct does not reveal its markers in reading view.
  await page.locator(".cm-strong").click();
  await expect(page.locator(".cm-line", { hasText: "bold" })).toHaveText("bold text with Beta");
  await page.keyboard.type("zzz");
  await expect(page.locator(".cm-content")).not.toContainText("zzz");
  await page.waitForTimeout(2500);
  expect(await mem(page, "Alpha.md")).toBe(A);
  expect(await writes(page)).toBe(0);

  await page.locator('[data-testid="reading-toggle"]').click();
  await expect(page.locator('.cm-content[contenteditable="true"]')).toHaveCount(1);
  await cursorToEnd(page);
  await page.keyboard.type("ok");
  await page.waitForTimeout(2500);
  expect(await mem(page, "Alpha.md")).toBe(A + "ok");
});

test("split panes mirror edits of the same note and save exactly once; layout survives a restart", async ({ page }) => {
  await openVault(page);
  await page.getByRole("treeitem", { name: "Alpha.md", exact: true }).click();
  await page.getByRole("treeitem", { name: "Beta.md", exact: true }).click({ modifiers: ["ControlOrMeta"] });
  await page.locator('[data-testid="tab"]').first().click();
  await expect(panes(page)).toHaveCount(1);

  await page.locator('[data-testid="split-right"]').click();
  await expect(panes(page)).toHaveCount(2);
  await expect(page.locator(".cm-content")).toHaveCount(2);

  // Type in the second pane: both editors show it, and exactly one write happens.
  await cursorToEnd(page, 1);
  await page.keyboard.type("XY");
  await expect(page.locator(".cm-content").nth(0)).toContainText("XY");
  await expect(page.locator(".cm-content").nth(1)).toContainText("XY");
  await page.waitForTimeout(2600);
  expect(await writes(page)).toBe(1);
  expect(await mem(page, "Alpha.md")).toBe(A + "XY");

  // A different note in the second pane (new tab there), shown in reading view.
  await page.getByRole("treeitem", { name: "Gamma.md", exact: true }).click({ modifiers: ["ControlOrMeta"] });
  await expect(tabTitles(panes(page).nth(1))).toHaveText(["Alpha", "Gamma"]);
  await page.locator('[data-testid="reading-toggle"]').nth(1).click();
  await expect(page.locator('.cm-content[contenteditable="false"]')).toHaveCount(1);
  await page.waitForTimeout(900); // layout save is debounced 500 ms

  // Restart: the same page reopens the vault (KV and in-memory vault survive in the mocks).
  await page.evaluate(() => sessionStorage.setItem("lattice-e2e-reopen", "1"));
  await page.reload();
  await expect(panes(page)).toHaveCount(2);
  await expect(tabTitles(panes(page).nth(0))).toHaveText(["Alpha", "Beta"]);
  await expect(tabTitles(panes(page).nth(1))).toHaveText(["Alpha", "Gamma"]);
  await expect(page.locator('.cm-content[contenteditable="false"]')).toHaveCount(1);
  await expect(page.locator(".cm-content").nth(1)).toContainText("gamma body");
  await page.waitForTimeout(2500);
  expect(await writes(page)).toBe(0);
});
