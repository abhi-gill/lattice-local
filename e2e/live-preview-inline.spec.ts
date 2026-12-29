import { test, expect, type Page } from "@playwright/test";

const NOTE = [
  "# Title",
  "",
  "**bold** and *em* and ==hi==",
  "",
  "- bullet",
  "",
  "- [ ] task",
  "",
  "> quote",
  "",
  "[link](http://example.com)",
].join("\n");

test.beforeEach(async ({ page }) => {
  await page.addInitScript((note) => {
    window.__SEED__ = [{ path: "Notes/Live.md", text: note }];
  }, NOTE);
  await page.goto("/harness.html");
  await page.getByRole("button", { name: "Open vault" }).click();
  await page.getByRole("treeitem", { name: "Notes", exact: true }).click();
  await page.getByRole("treeitem", { name: "Live.md", exact: true }).click();
  await expect(page.locator(".cm-content")).toBeVisible();
});

async function cursorToEnd(page: Page) {
  await page.locator(".cm-content").click();
  await page.keyboard.press("Control+End");
  await page.keyboard.press("Meta+ArrowDown");
}

const mem = (page: Page) => page.evaluate(() => window.__memvault.text("Notes/Live.md"));
const writes = (page: Page) => page.evaluate(() => window.__memvault.writeCount());

test("heading marker hides away from the cursor and shows when the line is clicked", async ({ page }) => {
  await cursorToEnd(page);
  const h1 = page.locator(".cm-line.cm-h1");
  await expect(h1).toHaveText("Title");
  await h1.click();
  await expect(h1).toHaveText("# Title");
  await cursorToEnd(page);
  await expect(h1).toHaveText("Title");
});

test("inline constructs render styled and markers are hidden", async ({ page }) => {
  await cursorToEnd(page);
  await expect(page.locator(".cm-strong")).toContainText("bold");
  await expect(page.locator(".cm-line", { hasText: "bold" })).toHaveText("bold and em and hi");
  await expect(page.locator(".cm-lp-bullet")).toHaveCount(1);
  await expect(page.locator(".cm-quote")).toHaveText("quote");
});

test("clicking the checkbox toggles the file text", async ({ page }) => {
  await cursorToEnd(page);
  await page.locator(".cm-task-checkbox").click();
  await page.waitForTimeout(2500);
  expect(await mem(page)).toBe(NOTE.replace("- [ ] task", "- [x] task"));
});

test("source mode shows every raw marker and toggles back", async ({ page }) => {
  await cursorToEnd(page);
  await page.getByTestId("mode-toggle").click();
  await expect(page.locator(".cm-line.cm-h1")).toHaveCount(0);
  const content = page.locator(".cm-content");
  await expect(content).toContainText("# Title");
  await expect(content).toContainText("**bold**");
  await expect(content).toContainText("- [ ] task");
  await page.getByTestId("mode-toggle").click();
  await expect(page.locator(".cm-line.cm-h1")).toHaveText("Title");
});

test("viewing, moving the cursor and toggling mode never write the file", async ({ page }) => {
  await cursorToEnd(page);
  await page.locator(".cm-line.cm-h1").click();
  await page.getByTestId("mode-toggle").click();
  await page.getByTestId("mode-toggle").click();
  await page.waitForTimeout(2500);
  expect(await writes(page)).toBe(0);
  expect(await mem(page)).toBe(NOTE);
});
