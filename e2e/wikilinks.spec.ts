import { test, expect, type Page } from "@playwright/test";

// NAV-02 in WebKit: click a rendered [[link]], create-on-click, [[ autocomplete, Mod+click in source mode.
const A = "See [[B]] and [[Missing]]\n\nend";

test.beforeEach(async ({ page }) => {
  await page.addInitScript((a) => {
    window.__SEED__ = [
      { path: "A.md", text: a },
      { path: "B.md", text: "# B root\n" },
      { path: "Folder/B.md", text: "# B in folder\n" },
    ];
  }, A);
  await page.goto("/harness.html");
  await page.getByRole("button", { name: "Open vault" }).click();
  await page.getByRole("treeitem", { name: "A.md", exact: true }).click();
  await expect(page.locator(".cm-content")).toBeVisible();
  await expect(page.locator(".cm-wikilink").first()).toBeVisible();
  // park the cursor away from the links so they render
  await page.locator(".cm-content").click();
  await page.keyboard.press("Meta+ArrowDown");
});

const mem = (page: Page, path: string) => page.evaluate((p) => window.__memvault.text(p), path);

test("clicking a rendered wikilink opens the target note in a tab", async ({ page }) => {
  await expect(page.locator(".cm-line").first()).toHaveText("See B and Missing");
  await page.locator(".cm-wikilink", { hasText: "B" }).first().click();
  await expect(page.locator('[data-testid="tab-title"]').filter({ hasText: "B" }).first()).toBeVisible();
  await expect(page.locator(".cm-content")).toContainText("B root");
});

test("unresolved links are styled differently and clicking creates the note then opens it", async ({ page }) => {
  await expect(page.locator(".cm-wikilink-unresolved")).toHaveText("Missing");
  await page.locator(".cm-wikilink-unresolved").click();
  await expect(page.locator('[data-testid="tab-title"]').filter({ hasText: "Missing" })).toBeVisible();
  const paths = await page.evaluate(() => window.__memvault.paths());
  expect(paths).toContain("Missing.md");
  expect(await mem(page, "Missing.md")).toBe("");
});

test("[[ autocomplete offers the ambiguous folder note and inserts the shortest unique text", async ({ page }) => {
  await page.locator(".cm-content").click();
  await page.keyboard.press("Meta+ArrowDown");
  await page.keyboard.press("Enter");
  await page.keyboard.type("[[Fo");
  const option = page.locator(".cm-tooltip-autocomplete li", { hasText: "Folder/B" });
  await expect(option).toBeVisible();
  await option.click();
  await page.waitForTimeout(2500);
  expect(await mem(page, "A.md")).toBe(A + "\n[[Folder/B]]");
});

test("Mod+click in source mode follows a link; plain click does not", async ({ page }) => {
  await page.getByTestId("mode-toggle").click();
  await expect(page.locator(".cm-content")).toContainText("[[B]]");
  const link = page.locator(".cm-line", { hasText: "See [[B]]" });
  await link.click({ position: { x: 40, y: 8 } });
  await expect(page.locator('[data-testid="tab-title"]')).toHaveText("A");
  await link.click({ position: { x: 40, y: 8 }, modifiers: ["Meta"] });
  await expect(page.locator('[data-testid="tab-title"]').filter({ hasText: "B" }).first()).toBeVisible();
});
