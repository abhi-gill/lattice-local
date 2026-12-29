import { test, expect, type Page } from "@playwright/test";

// NAV-05 / NAV-06 in WebKit: streamed global search, jump-to-match, stale-query handling, quick switcher.
// WebKit runs on macOS here (Mod = Meta); Control elsewhere.
const MOD = process.platform === "darwin" ? "Meta" : "Control";

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => {
    const seed: { path: string; text: string }[] = [];
    for (let i = 0; i < 40; i++) seed.push({ path: `Filler/Note ${String(i).padStart(2, "0")}.md`, text: `filler body ${i}\n` });
    seed.push({ path: "Callout.md", text: "# Callout\n\n> [!note] Heads up\n> the zebra crossed here\n" });
    seed.push({ path: "Front.md", text: "---\ntitle: zebra\ntags: [animals]\n---\n\nplain body\n" });
    seed.push({ path: "Emoji.md", text: `# Emoji\n\n${"\u{1F600}".repeat(30)} before the zebra and then some tail text\n` });
    seed.push({ path: "Unicorn.md", text: "only a unicorn lives here\n" });
    seed.push({ path: "Quarterly roadmap.md", text: "roadmap body\n" });
    seed.push({ path: "Alpha.md", text: "alpha body\n" });
    window.__SEED__ = seed;
  });
  await page.goto("/harness.html");
  await page.getByRole("button", { name: "Open vault" }).click();
  await expect(page.getByRole("treeitem", { name: "Alpha.md", exact: true })).toBeVisible();
});

const writes = (page: Page) => page.evaluate(() => window.__memvault.writeCount());
const tabTitles = (page: Page) => page.locator('[data-testid="tab-title"]');
const searchInput = (page: Page) => page.getByTestId("search-input");
const switcher = (page: Page) => page.getByRole("dialog", { name: "Quick switcher" });

async function openAlpha(page: Page) {
  await page.getByRole("treeitem", { name: "Alpha.md", exact: true }).click();
  await expect(page.locator(".cm-content")).toBeVisible();
}

async function openSwitcher(page: Page, query: string) {
  await page.keyboard.press(`${MOD}+o`);
  await expect(switcher(page)).toBeVisible();
  await page.keyboard.type(query);
}

test("Mod+Shift+F focuses Search and streams grouped, highlighted results", async ({ page }) => {
  await openAlpha(page);
  await page.keyboard.press(`${MOD}+Shift+f`);
  await expect(searchInput(page)).toBeFocused();
  await page.keyboard.type("zebra");
  const groups = page.getByTestId("search-group");
  await expect(groups).toHaveCount(3, { timeout: 2000 });
  await expect(groups.locator(".lattice-search-name")).toHaveText(["Callout", "Emoji", "Front"]);
  const marks = page.locator(".lattice-search-preview mark");
  await expect(marks).toHaveText(["zebra", "zebra", "zebra"]);
  await expect(page.getByTestId("search-summary")).toHaveText("3 results in 3 files");
  expect(await writes(page)).toBe(0);
});

test("clicking a result opens the note with the match selected", async ({ page }) => {
  await openAlpha(page);
  await page.keyboard.press(`${MOD}+Shift+f`);
  await page.keyboard.type("zebra");
  const emoji = page.locator('[data-testid="search-group"][data-path="Emoji.md"]');
  await expect(emoji).toBeVisible({ timeout: 2000 });
  await emoji.getByTestId("search-match").click();
  await expect(tabTitles(page)).toHaveText(["Emoji"]);
  await expect.poll(() => page.evaluate(() => window.getSelection()?.toString())).toBe("zebra");
  expect(await writes(page)).toBe(0);
});

test("a second query typed quickly replaces the first; stale results never show", async ({ page }) => {
  await openAlpha(page);
  await page.keyboard.press(`${MOD}+Shift+f`);
  await page.keyboard.type("zebra");
  await page.waitForTimeout(280); // the first search has started
  await searchInput(page).fill("unicorn");
  const groups = page.getByTestId("search-group");
  await expect(groups).toHaveCount(1, { timeout: 2000 });
  await expect(groups.first()).toHaveAttribute("data-path", "Unicorn.md");
  await page.waitForTimeout(600);
  await expect(groups).toHaveCount(1);
});

test("an invalid regex shows the message inline", async ({ page }) => {
  await openAlpha(page);
  await page.keyboard.press(`${MOD}+Shift+f`);
  await page.getByTestId("search-regex").click();
  await searchInput(page).fill("(");
  await expect(page.getByTestId("search-error")).toContainText("invalid regular expression", { timeout: 2000 });
});

test("switcher ranks a fuzzy name first; Mod+Enter opens it in a new tab", async ({ page }) => {
  await openAlpha(page);
  await openSwitcher(page, "roadmp");
  const first = page.getByTestId("switcher-item").first();
  await expect(first).toContainText("Quarterly roadmap");
  await page.keyboard.press(`${MOD}+Enter`);
  await expect(switcher(page)).toHaveCount(0);
  await expect(tabTitles(page)).toHaveText(["Alpha", "Quarterly roadmap"]);
  expect(await writes(page)).toBe(0);
});

test("Shift+Enter in the switcher creates a missing note", async ({ page }) => {
  await openAlpha(page);
  await openSwitcher(page, "Brand new idea");
  await expect(page.getByTestId("switcher-item").last()).toContainText('Create "Brand new idea"');
  await page.keyboard.press("Shift+Enter");
  await expect(switcher(page)).toHaveCount(0);
  await expect(tabTitles(page)).toHaveText(["Brand new idea"]);
  expect(await page.evaluate(() => window.__memvault.paths())).toContain("Brand new idea.md");
  expect(await page.evaluate(() => window.__memvault.text("Alpha.md"))).toBe("alpha body\n");
  expect(await writes(page)).toBe(0);
});
