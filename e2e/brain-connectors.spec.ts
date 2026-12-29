import { test, expect, type Page } from "@playwright/test";

// BRAIN-01/02/12 in WebKit: the Connectors settings UI against the mock backend.
const MOD = process.platform === "darwin" ? "Meta" : "Control";
const SECRET = "e2e-secret-value";

async function open(page: Page) {
  await page.addInitScript(() => {
    window.__SEED__ = [{ path: "A.md", text: "x\n" }];
  });
  await page.goto("/harness.html");
  await page.getByRole("button", { name: "Open vault" }).click();
  await expect(page.getByRole("treeitem", { name: "A.md", exact: true })).toBeVisible();
}

test("add preset, write-only credential, connect, origin warning, remove", async ({ page }) => {
  await open(page);
  await page.getByRole("tab", { name: "Brain", exact: true }).click();
  await page.getByTestId("brain-add").click();
  const modal = page.getByTestId("connectors-modal");
  await expect(modal).toBeVisible();

  await modal.getByTestId("connectors-add").click();
  await modal.getByTestId("brain-form-preset").selectOption("gbrain");
  await modal.getByTestId("brain-form-credential").fill(SECRET);
  await modal.getByTestId("brain-form-save").click();

  // Saved: the form (and its input) is gone, only "Credential saved" is shown, and the secret is nowhere.
  await expect(modal.getByTestId("connectors-cred")).toHaveText("Credential saved");
  await expect(modal.getByTestId("brain-form-credential")).toHaveCount(0);
  expect(await page.content()).not.toContain(SECRET);

  await modal.getByTestId("connectors-test").click();
  await expect(modal.getByTestId("connectors-test-result")).toHaveText("Connected");

  // Edit: the credential is never prefilled; changing the host shows the warning and gates Save.
  await modal.getByTestId("connectors-edit").click();
  await expect(modal.getByTestId("brain-form-cred-status")).toHaveText("Credential saved");
  await expect(modal.getByTestId("brain-form-credential")).toHaveCount(0);
  await modal.getByTestId("brain-form-endpoint").fill("https://elsewhere.example/mcp");
  await expect(modal.getByTestId("brain-form-origin-warning")).toContainText("delete this brain's saved credential");
  await expect(modal.getByTestId("brain-form-save")).toBeDisabled();
  await modal.getByTestId("brain-form-origin-confirm").check();
  await modal.getByTestId("brain-form-save").click();
  await expect(modal.getByTestId("connectors-cred")).toHaveText("No credential");
  expect(await page.content()).not.toContain(SECRET);

  // Remove with confirmation.
  await modal.getByTestId("connectors-remove").click();
  await expect(modal.getByTestId("connectors-remove-confirm")).toContainText("gbrain");
  await modal.getByTestId("connectors-remove-yes").click();
  await expect(modal.getByTestId("connectors-empty")).toBeVisible();
});

test("palette runs 'Brain: manage brains'", async ({ page }) => {
  await open(page);
  await page.keyboard.press(`${MOD}+p`);
  const palette = page.getByRole("dialog", { name: "Command palette" });
  await expect(palette).toBeVisible();
  await page.keyboard.type("Brain: manage");
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("connectors-modal")).toBeVisible();
  await expect(page.getByRole("dialog", { name: "Connectors" })).toBeVisible();
});
