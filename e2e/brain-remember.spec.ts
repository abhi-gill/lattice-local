import { test, expect, type Page } from "@playwright/test";

// BRAIN-07/10/11 in WebKit: the Remember dialog (explicit target) and the Queue tab, against the mock backend.
const MOD = process.platform === "darwin" ? "Meta" : "Control";

type Seed = Record<string, unknown>;

async function setup(page: Page, brains: Seed[]) {
  await page.addInitScript((b) => {
    window.__SEED__ = [{ path: "A.md", text: "x\n" }];
    window.__BRAINS__ = b as never;
  }, brains);
  await page.goto("/harness.html");
  await page.getByRole("button", { name: "Open vault" }).click();
  await expect(page.getByRole("treeitem", { name: "A.md", exact: true })).toBeVisible();
  await page.getByRole("tab", { name: "Brain", exact: true }).click();
}

async function openRememberFromPalette(page: Page) {
  await page.keyboard.press(`${MOD}+p`);
  await expect(page.getByRole("dialog", { name: "Command palette" })).toBeVisible();
  await page.keyboard.type("Brain: remember");
  await page.keyboard.press("Enter");
  const dialog = page.getByTestId("remember-modal");
  await expect(dialog).toBeVisible();
  return dialog;
}

const gb = (name: string, extra: Seed = {}) => ({ name, preset: "gbrain", health: "connected", ...extra });

test("palette opens Remember; with two writable brains nothing is preselected and Save waits for a choice", async ({ page }) => {
  await setup(page, [gb("Alpha"), gb("Beta")]);
  const dialog = await openRememberFromPalette(page);
  await expect(dialog.getByTestId("remember-radio")).toHaveCount(2);
  await expect(dialog.getByTestId("remember-radio").first()).not.toBeChecked();
  await expect(dialog.getByTestId("remember-radio").nth(1)).not.toBeChecked();
  const save = dialog.getByTestId("remember-save");
  await expect(save).toHaveText("Choose a brain");
  await dialog.getByTestId("remember-text").fill("buy oat milk");
  await expect(save).toBeDisabled();

  await dialog.getByTestId("remember-target").filter({ hasText: "Beta" }).getByRole("radio").check();
  await expect(save).toHaveText("Save to Beta");
  await expect(save).toBeEnabled();
  await save.click();
  await expect(dialog.getByTestId("remember-receipt")).toHaveText("Queued for Beta");
});

test("saved note shows in the chosen brain's Queue tab only", async ({ page }) => {
  await setup(page, [gb("Alpha", { writeOffline: true }), gb("Beta", { writeOffline: true })]);
  const dialog = await openRememberFromPalette(page);
  await dialog.getByTestId("remember-text").fill("offline thought");
  await dialog.getByTestId("remember-target").filter({ hasText: "Beta" }).getByRole("radio").check();
  await dialog.getByTestId("remember-save").click();
  await expect(dialog.getByTestId("remember-receipt")).toHaveText("Queued for Beta");
  await dialog.getByTestId("remember-close").click();

  const panel = page.getByTestId("brain-panel");
  await panel.getByTestId("brain-switcher").selectOption({ label: "Beta" });
  await panel.getByTestId("brain-subtab-queue").click();
  const item = panel.getByTestId("brain-queue-item");
  await expect(item).toHaveCount(1);
  await expect(item.getByTestId("brain-queue-preview")).toHaveText("offline thought");
  await expect(item.getByTestId("brain-queue-state")).toHaveText("Waiting to send");
  await expect(panel.getByTestId("brain-subtab-queue")).toHaveText("Queue (1)");

  // Alpha, the other brain, received nothing.
  await panel.getByTestId("brain-switcher").selectOption({ label: "Alpha" });
  await expect(panel.getByTestId("brain-queue-empty")).toBeVisible();

  // Back online: the pending item is delivered.
  await panel.getByTestId("brain-switcher").selectOption({ label: "Beta" });
  await page.evaluate(() => window.__brainTest.setWriteOnline("Beta", true));
  await expect(panel.getByTestId("brain-queue-item").getByTestId("brain-queue-state")).toHaveText("Saved");
});

test("read-only brain is listed disabled with the reason", async ({ page }) => {
  await setup(page, [gb("Alpha"), gb("Reader", { scopes: ["read"] })]);
  const dialog = await openRememberFromPalette(page);
  const reader = dialog.getByTestId("remember-target").filter({ hasText: "Reader" });
  await expect(reader.getByRole("radio")).toBeDisabled();
  await expect(reader.getByTestId("remember-reason")).toHaveText("Read-only brain");
  // Alpha is the only eligible brain and is the only possible target.
  await expect(dialog.getByTestId("remember-save")).toHaveText("Save to Alpha");
});

test("uncertain queue item says it may already be saved; discard asks first", async ({ page }) => {
  await setup(page, [gb("Alpha", { queue: [{ state: "uncertain", preview: "maybe sent" }] })]);
  const panel = page.getByTestId("brain-panel");
  await panel.getByTestId("brain-subtab-queue").click();
  await expect(panel.getByTestId("brain-queue-help")).toHaveText("May already be saved. Retry sends it again; Discard drops it.");
  await panel.getByTestId("brain-queue-discard").click();
  await expect(panel.getByTestId("brain-queue-confirm")).toBeVisible();
  await panel.getByTestId("brain-queue-discard-yes").click();
  await expect(panel.getByTestId("brain-queue-empty")).toBeVisible();
});

test("palette 'Brain: search' reveals the search input", async ({ page }) => {
  await setup(page, [gb("Alpha")]);
  await page.keyboard.press(`${MOD}+p`);
  await page.keyboard.type("Brain: search");
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("brain-search-input")).toBeFocused();
});
