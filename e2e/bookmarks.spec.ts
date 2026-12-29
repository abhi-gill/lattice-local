import { test, expect, type Page } from "@playwright/test";

// NAV-11 in WebKit: bookmarks live in an app-private store (never the vault), survive a restart and follow
// renames/deletes. WebKit runs on macOS here (Mod = Meta); Control elsewhere.
const MOD = process.platform === "darwin" ? "Meta" : "Control";

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => {
    window.__SEED__ = [
      { path: "Alpha.md", text: "alpha body\n" },
      { path: "Beta.md", text: "beta body\n" },
    ];
    // A reload after the first launch reopens the vault, like an app restart would.
    if (sessionStorage.getItem("lattice-e2e-reopen")) window.__REOPEN__ = "/mock/vault";
  });
  await page.goto("/harness.html");
  await page.getByRole("button", { name: "Open vault" }).click();
  await expect(page.getByRole("treeitem", { name: "Alpha.md", exact: true })).toBeVisible();
});

const paths = (page: Page) => page.evaluate(() => window.__memvault.paths());
const writes = (page: Page) => page.evaluate(() => window.__memvault.writeCount());
const items = (page: Page) => page.getByTestId("bookmark-item");

async function openAlpha(page: Page) {
  await page.getByRole("treeitem", { name: "Alpha.md", exact: true }).click();
  await expect(page.locator(".cm-content")).toBeVisible();
}

async function runCommand(page: Page, name: string) {
  await page.keyboard.press(`${MOD}+p`);
  await expect(page.getByRole("dialog", { name: "Command palette" })).toBeVisible();
  await page.keyboard.type(name);
  await expect(page.getByTestId("palette-item").first()).toContainText(name);
  await page.keyboard.press("Enter");
  await expect(page.getByRole("dialog", { name: "Command palette" })).toHaveCount(0);
}

async function showPanel(page: Page) {
  await page.getByRole("tab", { name: "Bookmarks" }).click();
  await expect(page.getByTestId("bookmarks-panel")).toBeVisible();
}

test("bookmark the current file via the palette; it shows in the panel and the label flips", async ({ page }) => {
  await openAlpha(page);
  await showPanel(page);
  await expect(page.getByText("No bookmarks yet")).toBeVisible();
  await runCommand(page, "Bookmark current file");
  await expect(items(page)).toHaveCount(1);
  await expect(page.getByTestId("bookmark-open")).toHaveText("Alpha");
  await page.keyboard.press(`${MOD}+p`);
  await page.keyboard.type("Remove bookmark from");
  await expect(page.getByTestId("palette-item").first()).toContainText("Remove bookmark from current file");
  await page.keyboard.press("Enter");
  await expect(items(page)).toHaveCount(0);
});

test("group + persistence across a restart; clicking a bookmark opens the note", async ({ page }) => {
  await openAlpha(page);
  await runCommand(page, "Bookmark current file");
  await showPanel(page);
  await page.getByTestId("bookmark-new-group").click();
  await page.getByTestId("bookmark-rename").fill("Work");
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("bookmark-group")).toContainText("Work");
  await page.locator('[data-type="file"]').getByTestId("bookmark-move").click();
  await page.getByTestId("bookmark-move-menu").getByRole("menuitem", { name: "Work" }).click();
  await expect(items(page)).toHaveCount(2);
  await page.waitForTimeout(700); // save is debounced 300 ms

  await page.evaluate(() => sessionStorage.setItem("lattice-e2e-reopen", "1"));
  await page.reload();
  await showPanel(page);
  await expect(page.getByTestId("bookmark-group")).toContainText("Work");
  await expect(page.getByTestId("bookmark-open")).toHaveText("Alpha");

  await page.getByTestId("bookmark-open").click();
  await expect(page.locator('[data-testid="tab-title"]').first()).toHaveText("Alpha");
  await expect(page.locator(".cm-content")).toContainText("alpha body");
});

test("a bookmark follows a rename and is dropped on delete", async ({ page }) => {
  await openAlpha(page);
  await runCommand(page, "Bookmark current file");
  await showPanel(page);
  await expect(items(page)).toHaveCount(1);
  await page.evaluate(() =>
    window.__memvault.emit("vault:file-changed", { changes: [{ path: "Renamed.md", kind: "renamed", from: "Alpha.md" }], overflow: false }),
  );
  await expect(page.getByTestId("bookmark-open")).toHaveText("Renamed");
  await expect(items(page).first()).toHaveAttribute("data-path", "Renamed.md");
  await expect(items(page).first()).not.toHaveClass(/missing/);
  await page.evaluate(() =>
    window.__memvault.emit("vault:file-changed", { changes: [{ path: "Renamed.md", kind: "deleted" }], overflow: false }),
  );
  await expect(items(page)).toHaveCount(0);
});

test("nothing is ever written into the vault by bookmarking", async ({ page }) => {
  const before = await paths(page);
  await openAlpha(page);
  await runCommand(page, "Bookmark current file");
  await showPanel(page);
  await page.getByTestId("bookmark-new-group").click();
  await page.keyboard.press("Enter");
  await page.getByTestId("bookmark-remove").first().click();
  await page.waitForTimeout(800);
  const after = await paths(page);
  expect(after).toEqual(before);
  expect(after.some((p) => p.includes(".obsidian") || p.includes("bookmarks"))).toBe(false);
  expect(await writes(page)).toBe(0);
  // The data went to the app-private store instead.
  const stored = await page.evaluate(() => sessionStorage.getItem("lattice-mock-bookmarks"));
  expect(stored).not.toBeNull();
});
