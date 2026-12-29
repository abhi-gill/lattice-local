import { test, expect } from "@playwright/test";

// BRAIN-02 in WebKit: OAuth sign-in from the Brain panel against the mock backend (no token anywhere).
test("authRequired OAuth brain: Sign in completes, then Sign out", async ({ page }) => {
  await page.addInitScript(() => {
    window.__SEED__ = [{ path: "A.md", text: "x\n" }];
    window.__BRAINS__ = [{ name: "Oauthy", auth: "oauth", health: "authRequired", hasCredential: false }] as never;
  });
  await page.goto("/harness.html");
  await page.getByRole("button", { name: "Open vault" }).click();
  await expect(page.getByRole("treeitem", { name: "A.md", exact: true })).toBeVisible();
  await page.getByRole("tab", { name: "Brain", exact: true }).click();
  const panel = page.getByTestId("brain-panel");
  await expect(panel.getByTestId("brain-reconnect")).toHaveCount(0);
  await panel.getByTestId("brain-signin").click();
  await expect(panel.getByTestId("brain-auth-phase")).toHaveText("Signed in");
  await expect(panel.getByTestId("brain-signout")).toBeVisible();
  await panel.getByTestId("brain-signout").click();
  await expect(panel.getByTestId("brain-signin")).toBeVisible();
});
