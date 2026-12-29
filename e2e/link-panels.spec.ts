import { test, expect, type Page } from "@playwright/test";

// NAV-03 / NAV-04 in WebKit: backlinks, outgoing and unresolved panels with the create flow.
test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => {
    window.__SEED__ = [
      { path: "A.md", text: "[[B]] [[Ghost]]\n" },
      { path: "B.md", text: "[[A]]\n" },
    ];
  });
  await page.goto("/harness.html");
  await page.getByRole("button", { name: "Open vault" }).click();
  await expect(page.getByRole("treeitem", { name: "A.md", exact: true })).toBeVisible();
});

const openNote = async (page: Page, name: string) => {
  await page.getByRole("treeitem", { name, exact: true }).click();
  await expect(page.locator('[data-testid="tab-title"]')).toHaveText(name.replace(/\.md$/, ""));
};
const tab = (page: Page, title: string) => page.getByRole("tab", { name: title, exact: true }).click();

test("backlinks, outgoing and unresolved panels with create flow", async ({ page }) => {
  // Backlinks of B list A with count 1.
  await openNote(page, "B.md");
  await tab(page, "Backlinks");
  const panel = page.getByTestId("backlinks-panel");
  await expect(panel.locator("button.name")).toHaveText(["A"]);
  await expect(panel.locator(".count")).toHaveText(["1"]);

  // Clicking the backlink opens A.
  await panel.locator("button.name").click();
  await expect(page.locator('[data-testid="tab-title"]').first()).toBeVisible();
  await expect(page.locator('[data-testid="tab-title"]').filter({ hasText: /^A$/ })).toBeVisible();

  // Outgoing of A: B resolved, Ghost unresolved.
  await tab(page, "Outgoing links");
  const out = page.getByTestId("outgoing-panel");
  await expect(out.locator('button[data-status="resolved"]')).toHaveText(["B"]);
  await expect(out.locator('button[data-status="unresolved"]')).toHaveText(["Ghost"]);

  // Unresolved panel: Ghost total 1.
  await tab(page, "Unresolved links");
  const un = page.getByTestId("unresolved-panel");
  await expect(un.getByTestId("unresolved-name")).toHaveText(["Ghost"]);
  await expect(un.getByTestId("unresolved-total")).toHaveText(["1"]);
  const writesBefore = await page.evaluate(() => window.__memvault.writeCount());

  // Create note: Ghost.md exists, shows in the explorer, row disappears; A not rewritten.
  await un.getByRole("button", { name: "Create note" }).click();
  await expect(un).toContainText("No unresolved links");
  await expect(page.getByRole("treeitem", { name: "Ghost.md", exact: true })).toBeVisible();
  expect(await page.evaluate(() => window.__memvault.paths())).toContain("Ghost.md");
  expect(await page.evaluate(() => window.__memvault.text("A.md"))).toBe("[[B]] [[Ghost]]\n");
  expect(await page.evaluate(() => window.__memvault.writeCount())).toBe(writesBefore);

  // A's outgoing now shows Ghost resolved.
  await openNote(page, "A.md");
  await tab(page, "Outgoing links");
  await expect(out.locator('button[data-status="resolved"]')).toHaveText(["B", "Ghost"]);
});
