import { test, expect, type Page } from "@playwright/test";

// BRAIN-08/09/12 in WebKit: Pages and Skills tabs plus the slot-mapping editor, against the mock backend.
// "Alpha" is a generic brain exposing pages/skills/a write tool; "Zed" is gbrain-shaped (no list_pages, no skills).
// Enabled brains sort by name, so Alpha is the active one.
async function setup(page: Page, behavior?: string) {
  await page.addInitScript((b) => {
    window.__SEED__ = [{ path: "A.md", text: "x\n" }];
    window.__BRAINS__ = [
      { name: "Alpha", health: "connected", full: true, behavior: b },
      { name: "Zed", preset: "gbrain", health: "connected" },
    ] as never;
  }, behavior);
  await page.goto("/harness.html");
  await page.getByRole("button", { name: "Open vault" }).click();
  await expect(page.getByRole("treeitem", { name: "A.md", exact: true })).toBeVisible();
  await page.getByRole("tab", { name: "Brain", exact: true }).click();
  return page.getByTestId("brain-panel");
}

test("pages tab: load more, open a page, hostile markup is text, stale is marked", async ({ page }) => {
  const panel = await setup(page, "offline-stale");
  await panel.getByTestId("brain-subtab-pages").click();
  const tab = panel.getByTestId("brain-pages-tab");
  await expect(tab.getByTestId("brain-pages-item")).toHaveCount(3);
  await expect(tab.getByTestId("brain-pages-stale")).toBeVisible();
  await tab.getByTestId("brain-pages-more").click();
  await expect(tab.getByTestId("brain-pages-item")).toHaveCount(6);
  await expect(tab.getByTestId("brain-pages-more")).toHaveCount(0);
  // Hostile title shows as text, not markup.
  await expect(tab.getByTestId("brain-pages-item").first()).toContainText("<b>Page 1</b>");
  await tab.getByTestId("brain-pages-item").first().getByRole("button").click();
  const body = tab.getByTestId("brain-page-body");
  await expect(body).toContainText("<script>window.__pwned = 1</script>");
  await expect(body.locator("script, img")).toHaveCount(0);
  await expect(tab.getByTestId("brain-page-stale")).toBeVisible();
  expect(await page.evaluate(() => (window as unknown as { __pwned?: number }).__pwned)).toBeUndefined();
});

test("skills tab is read-only and shows a skill body as text", async ({ page }) => {
  const panel = await setup(page);
  await panel.getByTestId("brain-subtab-skills").click();
  const tab = panel.getByTestId("brain-skills-tab");
  await expect(tab.getByTestId("brain-skills-header")).toHaveText("Read-only: skills are displayed, never run");
  await expect(tab.getByTestId("brain-skill")).toHaveCount(2);
  await expect(tab.getByRole("button")).toHaveText(["Refresh"]);
  await tab.getByTestId("brain-skill-name").first().click();
  const body = tab.getByTestId("brain-skill-body");
  await expect(body).toContainText("<script>window.__pwned = 1</script>");
  await expect(body.locator("script")).toHaveCount(0);
  await expect(tab.getByRole("button")).toHaveText(["Refresh"]);
});

test("a gbrain-shaped brain hides the Pages and Skills tabs", async ({ page }) => {
  const panel = await setup(page);
  await panel.getByTestId("brain-switcher").selectOption({ label: "Zed" });
  await expect(panel.getByTestId("brain-subtab-search")).toBeVisible();
  await expect(panel.getByTestId("brain-subtab-pages")).toHaveCount(0);
  await expect(panel.getByTestId("brain-subtab-skills")).toHaveCount(0);
  await expect(panel.locator('[data-slot="skills"]')).toContainText("not exposed by this brain");
});

test("slot mapping: confirm a suggestion, then map remember through the confirmation panel", async ({ page }) => {
  const panel = await setup(page);
  await panel.getByTestId("brain-manage").click();
  const modal = page.getByTestId("connectors-modal");
  await modal.getByTestId("connectors-edit").first().click();
  const slots = modal.getByTestId("slot-mapping");
  const row = (slot: string) => slots.locator(`[data-testid="slot-row"][data-slot="${slot}"]`);

  await expect(row("listPages").getByTestId("slot-source")).toHaveText("Suggested");
  await row("listPages").getByTestId("slot-confirm").click();
  await expect(row("listPages").getByTestId("slot-source")).toHaveText("You chose");

  // Remember: never suggested, no Confirm button, needs the explicit confirmation panel.
  await expect(row("remember").getByTestId("slot-source")).toHaveText("Not exposed");
  await expect(row("remember").getByTestId("slot-confirm")).toHaveCount(0);
  await row("remember").getByTestId("slot-select").selectOption("save_note");
  const confirm = slots.getByTestId("slot-remember-confirm");
  await expect(confirm).toContainText("save_note");
  // Hostile schema text is shown as text.
  await expect(confirm.getByTestId("slot-remember-schema")).toContainText("<img src=x onerror=alert(1)>");
  await expect(confirm.locator("img")).toHaveCount(0);
  await expect(confirm).toContainText("I confirm this tool saves data to Alpha");
  await expect(confirm.getByTestId("slot-remember-save")).toBeDisabled();
  await expect(row("remember").getByTestId("slot-source")).toHaveText("Not exposed"); // nothing sent yet
  await confirm.getByTestId("slot-remember-ack").check();
  await confirm.getByTestId("slot-remember-save").click();
  await expect(row("remember").getByTestId("slot-source")).toHaveText("You chose");
  await expect(row("remember").getByTestId("slot-tool")).toHaveText("save_note");
});
