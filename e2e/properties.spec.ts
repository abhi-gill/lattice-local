import { test, expect, type Page } from "@playwright/test";

// EDIT-03 in WebKit: property edits change only the touched bytes of the file on disk.
const QUIRKS =
  '---\ntype: meeting   # why\ntags: ["a", \'b\']\nlist:\n  - x\n  -   y\nname: \'quoted\'\nn: 1\n---\nbody text\n';
const QUIRKS_CRLF = "---\r\ntype: meeting   # why\r\nn: 1\r\n---\r\nbody\r\n";
const BAD = "---\nby: {{AGENT_SLUG}}/opus\n---\nbody\n";

test.beforeEach(async ({ page }) => {
  await page.addInitScript(
    ([a, b, c]) => {
      window.__SEED__ = [
        { path: "Quirks.md", text: a },
        { path: "QuirksCrlf.md", text: b },
        { path: "Bad.md", text: c },
      ];
    },
    [QUIRKS, QUIRKS_CRLF, BAD],
  );
  await page.goto("/harness.html");
  await page.getByRole("button", { name: "Open vault" }).click();
});

const mem = (page: Page, path: string) => page.evaluate((p) => window.__memvault.text(p), path);

async function openNote(page: Page, name: string) {
  await page.getByRole("treeitem", { name, exact: true }).click();
  await expect(page.locator(".cm-content")).toBeVisible();
  await expect(page.getByTestId("properties-panel")).toBeVisible();
}

/** Common prefix/suffix diff: returns the changed middle of each side. */
function diff(before: string, after: string) {
  let p = 0;
  while (p < before.length && p < after.length && before[p] === after[p]) p++;
  let s = 0;
  while (s < before.length - p && s < after.length - p && before[before.length - 1 - s] === after[after.length - 1 - s]) s++;
  return { prefix: p, suffix: s, removed: before.slice(p, before.length - s), added: after.slice(p, after.length - s) };
}

test("set: changing a value rewrites only that value", async ({ page }) => {
  await openNote(page, "Quirks.md");
  const input = page.locator('[data-key="type"] input');
  await input.fill("call");
  await input.press("Enter");
  await page.waitForTimeout(2500);
  const after = await mem(page, "Quirks.md");
  const d = diff(QUIRKS, after);
  expect(d.removed).toBe("meeting");
  expect(d.added).toBe("call");
  expect(after).toBe(QUIRKS.replace("type: meeting   # why", "type: call   # why"));
  expect(d.prefix + d.suffix + d.removed.length).toBe(QUIRKS.length);
});

test("add: inserted line sits before the closing fence and uses CRLF", async ({ page }) => {
  await openNote(page, "QuirksCrlf.md");
  await page.getByTestId("property-new-key").fill("status");
  await page.getByTestId("property-add").click();
  await page.waitForTimeout(2500);
  const after = await mem(page, "QuirksCrlf.md");
  const d = diff(QUIRKS_CRLF, after);
  expect(d.removed).toBe("");
  expect(d.added).toBe('status: ""\r\n');
  expect(after).toBe('---\r\ntype: meeting   # why\r\nn: 1\r\nstatus: ""\r\n---\r\nbody\r\n');
  expect(after).not.toMatch(/[^\r]\n/);
});

test("delete: removes the property line and nothing else", async ({ page }) => {
  await openNote(page, "Quirks.md");
  await page.locator('[data-key="n"]').getByRole("button", { name: "Delete n" }).click();
  await page.waitForTimeout(2500);
  const after = await mem(page, "Quirks.md");
  const d = diff(QUIRKS, after);
  expect(d.removed).toBe("n: 1\n");
  expect(d.added).toBe("");
  expect(after).toBe(QUIRKS.replace("n: 1\n", ""));
});

test("invalid frontmatter is read-only and never written", async ({ page }) => {
  await openNote(page, "Bad.md");
  await expect(page.getByTestId("properties-error")).toBeVisible();
  await expect(page.getByTestId("properties-error")).toContainText("Invalid YAML");
  await expect(page.getByTestId("property-new-key")).toBeDisabled();
  await expect(page.getByTestId("property-add")).toBeDisabled();
  await page.getByTestId("properties-edit-source").click();
  await page.waitForTimeout(2500);
  expect(await mem(page, "Bad.md")).toBe(BAD);
  expect(await page.evaluate(() => window.__memvault.writeCount())).toBe(0);
});
