import { test, expect, type Page } from "@playwright/test";

// M1 "usable app" happy path against the real front-end code over the mocked Rust side.
const ALPHA = "Alpha line one\nAlpha line two (no final newline)";
const CRLF = "crlf one\r\ncrlf two\r\ncrlf three\r\n";
const BOM = "﻿---\ntitle: Bom\n---\nbody text\n";

test.beforeEach(async ({ page }) => {
  await page.addInitScript(
    ([alpha, crlf, bom]) => {
      window.__SEED__ = [
        { path: "Notes/Alpha.md", text: alpha },
        { path: "Notes/Crlf.md", text: crlf },
        { path: "Notes/Bom.md", text: bom },
        { path: "Inbox/Todo.md", text: "- [ ] todo\n" },
        { path: "readme.md", text: "# readme\n" },
      ];
    },
    [ALPHA, CRLF, BOM] as const,
  );
  await page.goto("/harness.html");
});

async function openVault(page: Page) {
  await page.getByRole("button", { name: "Open vault" }).click();
  await expect(page.getByRole("treeitem", { name: "Notes" })).toBeVisible();
}

async function openNote(page: Page, folder: string, name: string) {
  const row = page.getByRole("treeitem", { name, exact: true });
  if (!(await row.isVisible())) await page.getByRole("treeitem", { name: folder, exact: true }).click();
  await page.getByRole("treeitem", { name, exact: true }).click();
  await expect(page.locator(".cm-content")).toBeVisible();
}

async function typeAtEnd(page: Page, text: string) {
  await page.locator(".cm-content").click();
  await page.keyboard.press("Control+End");
  await page.keyboard.press("Meta+ArrowDown");
  await page.keyboard.type(text);
}

const mem = (page: Page, path: string) => page.evaluate((p) => window.__memvault.text(p), path);
const writes = (page: Page) => page.evaluate(() => window.__memvault.writeCount());

test("opening a vault shows folders first, with folder icons", async ({ page }) => {
  await openVault(page);
  const rows = page.getByRole("treeitem");
  await expect(rows.nth(0)).toHaveText(/Inbox/);
  await expect(rows.nth(1)).toHaveText(/Notes/);
  await expect(rows.nth(2)).toHaveText(/readme\.md/);
  await expect(page.locator('[data-testid="folder-icon"]').first()).toBeVisible();
});

test("clicking a note opens it in a tab without writing", async ({ page }) => {
  await openVault(page);
  await openNote(page, "Notes", "Alpha.md");
  await expect(page.locator('[data-testid="tab-title"]')).toHaveText("Alpha");
  await expect(page.locator(".cm-content")).toContainText("Alpha line one");
  expect(await writes(page)).toBe(0);
});

test("typing autosaves byte-exactly (no added newline)", async ({ page }) => {
  await openVault(page);
  await openNote(page, "Notes", "Alpha.md");
  await typeAtEnd(page, " world");
  await page.waitForTimeout(2500);
  expect(await mem(page, "Notes/Alpha.md")).toBe(ALPHA + " world");
  expect(await writes(page)).toBe(1);
});

test("CRLF notes keep every line break CRLF", async ({ page }) => {
  await openVault(page);
  await openNote(page, "Notes", "Crlf.md");
  await typeAtEnd(page, "X");
  await page.waitForTimeout(2500);
  const stored = await mem(page, "Notes/Crlf.md");
  expect(stored).toBe(CRLF + "X");
  expect(stored.replace(/\r\n/g, "")).not.toMatch(/[\r\n]/);
});

test("BOM is preserved exactly once", async ({ page }) => {
  await openVault(page);
  await openNote(page, "Notes", "Bom.md");
  await typeAtEnd(page, "!");
  await page.waitForTimeout(2500);
  const stored = await mem(page, "Notes/Bom.md");
  expect(stored.startsWith("﻿---")).toBe(true);
  expect(stored.split("﻿").length - 1).toBe(1);
  expect(stored).toBe(BOM + "!");
});

test("switching between three tabs without edits writes nothing", async ({ page }) => {
  await openVault(page);
  await openNote(page, "Notes", "Alpha.md");
  // Cmd/Ctrl-click opens a note in a new tab (plain click reuses the current one).
  await page.getByRole("treeitem", { name: "Crlf.md", exact: true }).click({ modifiers: ["ControlOrMeta"] });
  await page.getByRole("treeitem", { name: "Bom.md", exact: true }).click({ modifiers: ["ControlOrMeta"] });
  const tabs = page.locator('[data-testid="tab"]');
  await expect(tabs).toHaveCount(3);
  for (const i of [0, 2, 1, 0, 1, 2]) await tabs.nth(i).click();
  await page.waitForTimeout(2500);
  expect(await writes(page)).toBe(0);
});

test.describe("context menu", () => {
  test("New note creates Untitled.md in the folder and opens it", async ({ page }) => {
    await openVault(page);
    await page.getByRole("treeitem", { name: "Inbox", exact: true }).click({ button: "right" });
    await page.getByRole("menuitem", { name: "New note" }).click();
    await expect.poll(() => page.evaluate(() => window.__memvault.paths())).toContain("Inbox/Untitled.md");
    await expect(page.locator('[data-testid="tab-title"]')).toHaveText("Untitled");
  });

  test("Delete asks to confirm and removes the row", async ({ page }) => {
    await openVault(page);
    await page.getByRole("treeitem", { name: "Inbox", exact: true }).click();
    const row = page.getByRole("treeitem", { name: "Todo.md", exact: true });
    await row.click({ button: "right" });
    await page.getByRole("menuitem", { name: "Delete" }).click();
    await expect(page.getByRole("dialog")).toContainText("Move 'Todo.md' to trash?");
    expect(await page.evaluate(() => window.__memvault.paths())).toContain("Inbox/Todo.md");
    await page.getByRole("button", { name: "Move to trash" }).click();
    await expect(row).toHaveCount(0);
    expect(await page.evaluate(() => window.__memvault.paths())).not.toContain("Inbox/Todo.md");
  });
});

test("the last vault is reopened on launch", async ({ page }) => {
  await page.addInitScript(() => {
    window.__REOPEN__ = "/mock/vault";
  });
  await page.reload();
  await expect(page.getByRole("treeitem", { name: "Notes" })).toBeVisible();
});
