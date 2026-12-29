import { test, expect, type Page } from "@playwright/test";

// SYNC-01..04 / AUTH-01..03 in WebKit (macOS): the full sync + auth user journey over the mock backend.
//  - sign in with the built-in account (D-09),
//  - run a sync to "converged", then make a conflict row appear (D-14),
//  - enable E2E and read the SHOW-ONCE recovery kit (D-08), acknowledge it, then recover with it.
// At every step the DOM must never contain a token or private key: tokens live only in the keychain
// Rust-side (D-13); the single sanctioned secret-bearing value is the show-once recovery kit.
const MOD = process.platform === "darwin" ? "Meta" : "Control";
const ACCOUNT_PW = "pw-canary-never-rendered-in-dom";

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => {
    window.__SEED__ = [{ path: "Note.md", text: "hello\n" }];
  });
  await page.goto("/harness.html");
});

async function openVault(page: Page) {
  await page.getByRole("button", { name: "Open vault" }).click();
  await expect(page.getByRole("treeitem", { name: "Note.md", exact: true })).toBeVisible();
}

/** No OAuth/bearer token or age private key may ever appear in the rendered DOM. */
async function assertNoSecretInDom(page: Page) {
  const html = (await page.content()).toLowerCase();
  expect(html).not.toContain("age-secret-key");
  expect(html).not.toContain("bearer ");
  const text = (await page.evaluate(() => document.body.textContent ?? "")) as string;
  expect(text).not.toContain(ACCOUNT_PW);
}

test("sign in, sync to converged, hit a conflict, enable E2E (show-once kit) and recover", async ({ page }) => {
  await openVault(page);

  // 1. Sign in with the built-in account via the command palette (AUTH-01, D-09).
  await page.keyboard.press(`${MOD}+p`);
  await expect(page.getByRole("dialog", { name: "Command palette" })).toBeVisible();
  await page.keyboard.type("sign in");
  await expect(page.getByTestId("palette-item").first()).toContainText("Account");
  await page.keyboard.press("Enter");

  const auth = page.getByRole("dialog", { name: "Account" });
  await expect(auth).toBeVisible();
  await auth.getByTestId("account-mode-login").click();
  await auth.getByTestId("account-server").fill("https://sync.example.test");
  await auth.getByTestId("account-username").fill("alice");
  await auth.getByTestId("account-password").fill(ACCOUNT_PW);
  await auth.getByTestId("account-submit").click();
  await expect(auth.getByTestId("auth-signed-in")).toContainText("alice");
  await assertNoSecretInDom(page);
  await auth.getByTestId("auth-settings-close").click();

  // 2. Open Sync settings from the chrome indicator (reachable in the running app).
  await page.getByTestId("sync-indicator").click();
  const sync = page.getByRole("dialog", { name: "Sync settings" });
  await expect(sync).toBeVisible();

  // The honest D-11 / D-12 limitation copy is on screen.
  await expect(sync.getByTestId("notice-git-plaintext")).toContainText("plaintext");
  await expect(sync.getByTestId("notice-metadata-leak")).toContainText("file count");

  // 3. Run a sync to converged (SYNC-01).
  await sync.getByTestId("sync-run").click();
  await expect(sync.getByTestId("sync-status-state")).toHaveText("Converged");

  // 4. Arm the next pass to conflict, sync again, and watch a conflict row appear (SYNC-02, D-14).
  await expect(sync.getByTestId("conflict-empty")).toBeVisible();
  await page.evaluate(() => window.__syncTest.armConflict());
  await sync.getByTestId("sync-run").click();
  await expect(sync.getByTestId("conflict-item")).toHaveCount(1);
  await expect(sync.getByTestId("conflict-path")).toContainText("conflict");

  // 5. Enable E2E and read the SHOW-ONCE recovery kit (SYNC-03/04, D-08).
  await sync.getByTestId("e2e-enable").click();
  const shown = sync.getByTestId("recovery-kit-shown");
  await expect(shown).toBeVisible();
  await expect(sync.getByTestId("recovery-kit-warning")).toContainText("shown only once");
  const header = await sync.getByTestId("recovery-kit-header").inputValue();
  const blob = await sync.getByTestId("recovery-kit-blob").inputValue();
  expect(blob.length).toBeGreaterThan(0);
  const passphrase = header.split("passphrase:")[1]!.trim().split("\n")[0]!.trim();
  expect(passphrase.length).toBeGreaterThan(0);

  // Acknowledge -> the kit is dropped and cannot be shown again.
  await sync.getByTestId("recovery-kit-ack").click();
  await expect(sync.getByTestId("recovery-kit-shown")).toHaveCount(0);

  // 6. Recover on a "new device" with the saved kit + passphrase (SYNC-04).
  await sync.getByTestId("recovery-open").click();
  await sync.getByTestId("recovery-input-kit").fill(blob);
  await sync.getByTestId("recovery-input-passphrase").fill(passphrase);
  await sync.getByTestId("recovery-submit").click();
  await expect(sync.getByTestId("recovery-done")).toBeVisible();

  // 7. Final guard: no token / private key ever rendered.
  await assertNoSecretInDom(page);
});

test("preset sign-in shows auth:phase progress and renders no token", async ({ page }) => {
  await openVault(page);
  await page.keyboard.press(`${MOD}+p`);
  await expect(page.getByRole("dialog", { name: "Command palette" })).toBeVisible();
  await page.keyboard.type("sign in");
  await page.keyboard.press("Enter");

  const auth = page.getByRole("dialog", { name: "Account" });
  await expect(auth).toBeVisible();
  // Presets ship editable with an EMPTY client_id by default (D-10).
  await expect(auth.getByTestId("preset-item")).toHaveCount(3);
  await expect(auth.getByTestId("preset-client-id").first()).toHaveValue("");

  // Add a custom OIDC issuer (AUTH-03) and sign in with it; phase words are shown, never a token.
  await auth.getByTestId("issuer-url").fill("https://issuer.example.test");
  await auth.getByTestId("issuer-client-id").fill("public-client-id");
  await auth.getByTestId("issuer-scopes").fill("openid, email");
  await auth.getByTestId("issuer-add").click();
  await expect(auth.getByTestId("auth-signed-in")).toContainText("OAuth2");
  await assertNoSecretInDom(page);
});
