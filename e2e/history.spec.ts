import { test, expect, type Page } from "@playwright/test";

// NAV-12 in WebKit: version history dialog lists snapshots, shows changes, and restores through the
// ordinary (undoable, autosaved) buffer path while keeping the file's BOM / line-ending conventions.
const MOD = process.platform === "darwin" ? "Meta" : "Control";
const BOM = "﻿";
const T0 = Date.UTC(2026, 9, 25, 12, 0, 0);
const MIN6 = 6 * 60 * 1000;

async function boot(page: Page, files: { path: string; text: string }[]) {
  await page.addInitScript((seed) => {
    window.__SEED__ = seed;
  }, files);
  await page.goto("/harness.html");
  await page.getByRole("button", { name: "Open vault" }).click();
  await expect(page.getByRole("treeitem", { name: "H.md", exact: true })).toBeVisible();
  await page.getByRole("treeitem", { name: "H.md", exact: true }).click();
  await expect(page.locator(".cm-content")).toBeVisible();
}

const mem = (page: Page, p: string) => page.evaluate((x) => window.__memvault.text(x), p);
const setNow = (page: Page, ms: number) => page.evaluate((x) => window.__memvault.setNow(x), ms);

/** Append `s` at the document end and wait for the autosave debounce to write it. */
async function append(page: Page, s: string, now: number) {
  await setNow(page, now);
  await page.locator(".cm-content").click();
  await page.keyboard.press(`${MOD}+ArrowDown`);
  await page.keyboard.type(s);
  await page.waitForTimeout(2600);
}

async function openHistory(page: Page) {
  await page.keyboard.press(`${MOD}+p`);
  await page.keyboard.type("File recovery");
  await page.keyboard.press("Enter");
  await expect(page.getByRole("dialog", { name: "Version history" })).toBeVisible();
}

const items = (page: Page) => page.getByTestId("history-item");

async function restoreOldest(page: Page, expectedCount: number) {
  await openHistory(page);
  await expect(items(page)).toHaveCount(expectedCount);
  await items(page).last().click();
  await page.getByTestId("history-restore").click();
  await expect(page.getByTestId("history-confirm")).toContainText("Current text is saved first");
  await page.getByTestId("history-confirm-yes").click();
  await expect(page.getByRole("dialog", { name: "Version history" })).toHaveCount(0);
}

test("lists versions, shows changes and restores the oldest; vault text equals it after autosave", async ({ page }) => {
  await boot(page, [{ path: "H.md", text: "one\n" }]);
  await append(page, "2", T0);
  await append(page, "3", T0 + MIN6);
  await append(page, "4", T0 + 2 * MIN6);
  expect(await mem(page, "H.md")).toBe("one\n234");

  await openHistory(page);
  expect(await items(page).count()).toBeGreaterThanOrEqual(2);
  await items(page).last().click();
  await expect(page.getByTestId("history-preview")).toContainText("one");
  await page.getByTestId("history-changes").click();
  await expect(page.getByTestId("history-preview").locator(".cm-changedLine").first()).toBeVisible();
  await expect(page.getByTestId("history-preview")).toContainText("234");
  await page.keyboard.press("Escape");
  await expect(page.getByRole("dialog", { name: "Version history" })).toHaveCount(0);

  await restoreOldest(page, 3);
  await expect(page.locator(".cm-content")).toHaveText("one");
  await page.waitForTimeout(2600);
  expect(await mem(page, "H.md")).toBe("one\n");
});

test("Mod+Z after a restore returns to the pre-restore text", async ({ page }) => {
  await boot(page, [{ path: "H.md", text: "one\n" }]);
  await append(page, "2", T0);
  await append(page, "3", T0 + MIN6);
  await restoreOldest(page, 2);
  await expect(page.locator(".cm-content")).toHaveText("one");
  await page.keyboard.press(`${MOD}+z`);
  await expect(page.locator(".cm-content")).toContainText("one");
  await expect(page.locator(".cm-content")).toContainText("23");
  await page.waitForTimeout(2600);
  expect(await mem(page, "H.md")).toBe("one\n23");
});

test("a CRLF note restores with CRLF preserved", async ({ page }) => {
  await boot(page, [{ path: "H.md", text: "a\r\nb\r\n" }]);
  await append(page, "X", T0);
  await append(page, "Y", T0 + MIN6);
  await restoreOldest(page, 2);
  await page.waitForTimeout(2600);
  expect(await mem(page, "H.md")).toBe("a\r\nb\r\n");
});

test("a BOM note restores with exactly one BOM", async ({ page }) => {
  await boot(page, [{ path: "H.md", text: BOM + "one\n" }]);
  await append(page, "2", T0);
  await append(page, "3", T0 + MIN6);
  await restoreOldest(page, 2);
  await page.waitForTimeout(2600);
  const text = await mem(page, "H.md");
  expect(text).toBe(BOM + "one\n");
  expect(text.split(BOM).length - 1).toBe(1);
});
