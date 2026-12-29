import { test, expect } from "@playwright/test";

test("harness boots the real app against an in-memory vault", async ({ page }) => {
  await page.addInitScript(() => {
    window.__SEED__ = [
      { path: "a.md", text: "# A\n" },
      { path: "dir/b.md", text: "﻿b\r\n" },
    ];
  });
  await page.goto("/harness.html");
  await expect(page.getByRole("button", { name: "Open vault" })).toBeVisible();
  const paths = await page.evaluate(() => window.__memvault.paths());
  expect(paths).toEqual(expect.arrayContaining(["a.md", "dir/b.md"]));
  await page.getByRole("button", { name: "Open vault" }).click();
  await expect(page.getByText("/mock/vault")).toBeVisible();
  expect(await page.evaluate(() => window.__memvault.writeCount())).toBe(0);
});
