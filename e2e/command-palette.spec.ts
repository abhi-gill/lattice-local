import { test, expect, type Page } from "@playwright/test";

// NAV-07: command palette + global hotkeys. WebKit runs on macOS here (Mod = Meta); Control elsewhere.
const MOD = process.platform === "darwin" ? "Meta" : "Control";
const A = "# Title\n\nalpha body\n";
const B = "beta body\n";

test.beforeEach(async ({ page }) => {
  await page.addInitScript(
    ([a, b]) => {
      window.__SEED__ = [
        { path: "Alpha.md", text: a },
        { path: "Beta.md", text: b },
      ];
    },
    [A, B] as const,
  );
  await page.goto("/harness.html");
});

const writes = (page: Page) => page.evaluate(() => window.__memvault.writeCount());
const paths = (page: Page) => page.evaluate(() => window.__memvault.paths());
const panes = (page: Page) => page.locator('[data-testid="pane"]');
const tabTitles = (page: Page) => page.locator('[data-testid="tab-title"]');
const dialog = (page: Page) => page.getByRole("dialog", { name: "Command palette" });

async function openVault(page: Page) {
  await page.getByRole("button", { name: "Open vault" }).click();
  await expect(page.getByRole("treeitem", { name: "Alpha.md", exact: true })).toBeVisible();
  await page.getByRole("treeitem", { name: "Alpha.md", exact: true }).click();
  await expect(page.locator(".cm-content")).toBeVisible();
}

async function palette(page: Page, query: string) {
  await page.keyboard.press(`${MOD}+p`);
  await expect(dialog(page)).toBeVisible();
  await page.keyboard.type(query);
}

test("palette opens, filters and runs 'Create new note' creating an empty Untitled.md", async ({ page }) => {
  await openVault(page);
  await palette(page, "new note");
  await expect(page.getByTestId("palette-item").first()).toContainText("Create new note");
  await page.keyboard.press("Enter");
  await expect(dialog(page)).toHaveCount(0);
  await expect(tabTitles(page)).toHaveText(["Alpha", "Untitled"]);
  expect(await paths(page)).toContain("Untitled.md");
  expect(await page.evaluate(() => window.__memvault.text("Untitled.md"))).toBe("");
  await page.waitForTimeout(2200);
  // Creating a note is a create, not a write.
  expect(await writes(page)).toBe(0);
});

test("Mod+W closes the active tab", async ({ page }) => {
  await openVault(page);
  await page.getByRole("treeitem", { name: "Beta.md", exact: true }).click({ modifiers: ["ControlOrMeta"] });
  await expect(tabTitles(page)).toHaveText(["Alpha", "Beta"]);
  await page.keyboard.press(`${MOD}+w`);
  await expect(tabTitles(page)).toHaveText(["Alpha"]);
  expect(await writes(page)).toBe(0);
});

test("choosing 'Split right' from the palette creates a second pane", async ({ page }) => {
  await openVault(page);
  await palette(page, "split");
  await expect(page.getByTestId("palette-item").first()).toContainText("Split");
  await page.locator('[data-testid="palette-item"]', { hasText: "Split right" }).click();
  await expect(dialog(page)).toHaveCount(0);
  await expect(panes(page)).toHaveCount(2);
});

test("'reading' toggles reading view and typing is then ignored; Escape closes the palette", async ({ page }) => {
  await openVault(page);
  await palette(page, "reading");
  await page.keyboard.press("Enter");
  await expect(page.locator('.cm-content[contenteditable="false"]')).toHaveCount(1);
  await page.locator(".cm-content").click();
  await page.keyboard.type("zzz");
  await expect(page.locator(".cm-content")).not.toContainText("zzz");
  await page.waitForTimeout(2200);
  expect(await writes(page)).toBe(0);

  await page.keyboard.press(`${MOD}+p`);
  await expect(dialog(page)).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(dialog(page)).toHaveCount(0);
});
