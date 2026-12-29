import { test, expect, type Page } from "@playwright/test";

// NAV-08 tags, NAV-09 outline, NAV-10 live word count in WebKit.
// Counted words: Heading One (2) + Sub (1) + alpha beta (2) = 5; the frontmatter is excluded.
const NOTE = "---\ntitle: many frontmatter words that must not count\n---\n## Heading One\n### Sub\n#alpha/beta\n";

test.beforeEach(async ({ page }) => {
  await page.addInitScript((text) => {
    window.__SEED__ = [{ path: "Note.md", text }];
  }, NOTE);
  await page.goto("/harness.html");
  await page.getByRole("button", { name: "Open vault" }).click();
  await page.getByRole("treeitem", { name: "Note.md", exact: true }).click();
  await expect(page.locator(".cm-content")).toBeVisible();
});

const tab = (page: Page, title: string) => page.getByRole("tab", { name: title, exact: true }).click();

test("live word count excludes frontmatter and follows typing", async ({ page }) => {
  await expect(page.getByTestId("status-words")).toHaveText("5 words");
  await page.locator(".cm-content").click();
  await page.keyboard.press("Control+End");
  await page.keyboard.press("Meta+ArrowDown");
  await page.keyboard.type(" extra words");
  await expect(page.getByTestId("status-words")).toHaveText("7 words");
});

test("outline lists headings and clicking moves the cursor", async ({ page }) => {
  await tab(page, "Outline");
  const panel = page.getByTestId("outline-panel");
  await expect(panel.locator("button.lattice-outline-item")).toHaveText(["Heading One", "Sub"]);
  await panel.getByRole("button", { name: "Sub", exact: true }).click();
  // The cursor sits at the start of the heading line: typed text lands before its marker.
  await page.keyboard.type("Z");
  await expect(page.locator(".cm-content")).toContainText("Z### Sub");
});

test("outline updates while typing before save", async ({ page }) => {
  await tab(page, "Outline");
  await page.locator(".cm-content").click();
  await page.keyboard.press("Control+End");
  await page.keyboard.press("Meta+ArrowDown");
  await page.keyboard.type("\n#### Fresh");
  await expect(page.getByTestId("outline-panel").locator("button.lattice-outline-item")).toHaveText([
    "Heading One",
    "Sub",
    "Fresh",
  ]);
});

test("tags panel shows the hierarchy and filters notes", async ({ page }) => {
  await tab(page, "Tags");
  const panel = page.getByTestId("tags-panel");
  const rows = panel.getByTestId("tag-row");
  await expect(rows).toHaveCount(2);
  await expect(rows.nth(0)).toContainText("alpha");
  await expect(rows.nth(1)).toContainText("beta");
  await expect(rows.nth(1).locator(".count")).toHaveText("1");
  await rows.nth(1).locator("button.name").click();
  await expect(panel.getByTestId("tags-results").locator("button.name")).toHaveText(["Note"]);
});
