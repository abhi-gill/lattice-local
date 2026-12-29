import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { test, expect, type Page } from "@playwright/test";

const NOTE = [
  "intro",
  "",
  "| a | b |",
  "|:--|--:|",
  "| **x** | [[N]] |",
  "",
  "> [!warning] Careful",
  "> body line",
  "",
  "- one",
  "\t- two",
  "\t\t- three",
  "",
  "```js",
  "const x = 1;",
  "```",
  "",
  "end",
].join("\n");

async function openNote(page: Page, name: string, text: string) {
  await page.addInitScript(
    ([n, t]) => {
      window.__SEED__ = [{ path: `Notes/${n}`, text: t }];
    },
    [name, text],
  );
  await page.goto("/harness.html");
  await page.getByRole("button", { name: "Open vault" }).click();
  await page.getByRole("treeitem", { name: "Notes", exact: true }).click();
  await page.getByRole("treeitem", { name: name, exact: true }).click();
  await expect(page.locator(".cm-content")).toBeVisible();
}

const mem = (page: Page, name: string) => page.evaluate((n) => window.__memvault.text(`Notes/${n}`), name);
const writes = (page: Page) => page.evaluate(() => window.__memvault.writeCount());

async function toTop(page: Page) {
  await page.locator(".cm-content").click();
  await page.keyboard.press("Meta+ArrowUp");
}

test("table renders as HTML and reveals its source when the cursor enters, then re-renders", async ({ page }) => {
  await openNote(page, "Blocks.md", NOTE);
  await toTop(page);
  await expect(page.locator(".cm-table-widget table")).toHaveCount(1);
  await expect(page.locator(".cm-table-widget th").first()).toHaveText("a");
  await expect(page.locator(".cm-table-widget strong")).toHaveText("x");
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("ArrowDown");
  await expect(page.locator(".cm-table-source").first()).toBeVisible();
  await expect(page.locator(".cm-table-widget table")).toHaveCount(0);
  await page.keyboard.press("Meta+ArrowUp");
  await expect(page.locator(".cm-table-widget table")).toHaveCount(1);
});

test("clicking the table reveals the source", async ({ page }) => {
  await openNote(page, "Blocks.md", NOTE);
  await toTop(page);
  await page.locator(".cm-table-widget").click();
  await expect(page.locator(".cm-table-source").first()).toBeVisible();
  await expect(page.locator(".cm-table-widget table")).toHaveCount(0);
});

test("callout shows its icon, title and styled body lines", async ({ page }) => {
  await openNote(page, "Blocks.md", NOTE);
  await toTop(page);
  await expect(page.locator(".cm-callout-title")).toContainText("Careful");
  await expect(page.locator(".cm-callout-icon")).toHaveCount(1);
  await expect(page.locator(".cm-callout.cm-callout-warning")).toHaveCount(2);
});

test("fenced code lines carry cm-codeblock", async ({ page }) => {
  await openNote(page, "Blocks.md", NOTE);
  await toTop(page);
  await expect(page.locator(".cm-line.cm-codeblock")).toHaveCount(3);
  await expect(page.locator(".cm-line.cm-codeblock", { hasText: "const x" })).toHaveCount(1);
});

test("Tab on a tab-indented nested list line inserts a tab and nothing else changes", async ({ page }) => {
  await openNote(page, "Blocks.md", NOTE);
  await page.locator(".cm-line", { hasText: "three" }).click();
  await page.keyboard.press("End");
  await page.keyboard.press("Tab");
  await page.waitForTimeout(2500);
  expect(await mem(page, "Blocks.md")).toBe(NOTE.replace("\t\t- three", "\t\t\t- three"));
});

test("viewing and moving the cursor through every block never writes the file", async ({ page }) => {
  await openNote(page, "Blocks.md", NOTE);
  await toTop(page);
  for (let i = 0; i < 18; i++) await page.keyboard.press("ArrowDown");
  await page.waitForTimeout(2500);
  expect(await writes(page)).toBe(0);
  expect(await mem(page, "Blocks.md")).toBe(NOTE);
});

test("a 3,000-line document scrolls top to bottom without errors or a position jump", async ({ page }) => {
  const out = path.join(os.tmpdir(), `lattice-long-${process.pid}.md`);
  execFileSync("node", ["scripts/make-long-doc.mjs", "3000", out]);
  const text = fs.readFileSync(out, "utf8");
  fs.rmSync(out);
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  await openNote(page, "Long.md", text);
  const scroller = page.locator(".cm-scroller");
  for (let i = 0; i < 6; i++) {
    await scroller.evaluate((el) => el.scrollTo(0, el.scrollHeight));
    await page.waitForTimeout(150);
  }
  const gap = await scroller.evaluate((el) => el.scrollHeight - el.clientHeight - el.scrollTop);
  expect(gap).toBeLessThanOrEqual(30);
  await expect(page.locator(".cm-content")).toContainText("Section");
  expect(errors).toEqual([]);
  expect(await writes(page)).toBe(0);
});
