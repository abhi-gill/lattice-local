import { test, expect, type Page } from "@playwright/test";

// BRAIN-03 in WebKit: the Brain sidebar panel against the mock backend.
const HOSTILE = "<img src=x onerror=window.__pwn=1>";

async function open(page: Page) {
  await page.goto("/harness.html");
  await page.getByRole("button", { name: "Open vault" }).click();
  await expect(page.getByRole("treeitem", { name: "A.md", exact: true })).toBeVisible();
}
const tab = (page: Page, title: string) => page.getByRole("tab", { name: title, exact: true }).click();

test("empty state with no brains", async ({ page }) => {
  await page.addInitScript(() => {
    window.__SEED__ = [{ path: "A.md", text: "x\n" }];
  });
  await open(page);
  await tab(page, "Brain");
  const panel = page.getByTestId("brain-panel");
  await expect(panel).toContainText("No brains configured");
  await expect(panel.getByRole("button", { name: "Add brain" })).toBeVisible();
});

test("switcher, authRequired state, persistence across remount, tools as text", async ({ page }) => {
  await page.addInitScript((hostile) => {
    window.__SEED__ = [{ path: "A.md", text: "x\n" }];
    window.__BRAINS__ = [
      { name: "gbrain", preset: "gbrain", health: "connected", tools: ["search", hostile] },
      { name: "Notes", health: "authRequired", hasCredential: false },
    ];
  }, HOSTILE);
  await open(page);
  await tab(page, "Brain");
  const panel = page.getByTestId("brain-panel");
  const switcher = panel.getByLabel("Active brain");
  await expect(switcher.locator("option")).toHaveText(["gbrain", "Notes"]);
  await expect(panel.getByTestId("brain-status")).toHaveText("Connected");

  // Tools inventory lists names; the img-looking name is text, not an element.
  const tools = panel.getByTestId("brain-tool");
  await expect(tools).toHaveText(["search", HOSTILE]);
  await expect(panel.locator("img")).toHaveCount(0);
  expect(await page.evaluate(() => (window as unknown as { __pwn?: number }).__pwn)).toBeUndefined();
  await expect(panel.locator('[data-slot="skills"]')).toContainText("not exposed by this brain");

  // Switch to Notes: authRequired explanation and Reconnect.
  await switcher.selectOption({ label: "Notes" });
  await expect(panel.getByTestId("brain-status")).toHaveText("Sign-in required");
  await expect(panel.getByTestId("brain-note")).toBeVisible();
  await expect(panel.getByRole("button", { name: "Reconnect" })).toBeVisible();

  // The choice survives remounting the panel (restored from UI KV).
  await tab(page, "Backlinks");
  await tab(page, "Brain");
  await expect(page.getByTestId("brain-panel").getByLabel("Active brain")).toHaveValue(/mock-/);
  await expect(page.getByTestId("brain-panel").getByTestId("brain-status")).toHaveText("Sign-in required");
});

test("reacts to brain:health events and scope selector lists brains", async ({ page }) => {
  await page.addInitScript(() => {
    window.__SEED__ = [{ path: "A.md", text: "x\n" }];
    window.__BRAINS__ = [{ name: "gbrain", preset: "gbrain", health: "connected" }, { name: "Notes", health: "connected" }];
  });
  await open(page);
  await tab(page, "Brain");
  const panel = page.getByTestId("brain-panel");
  await expect(panel.getByTestId("brain-status")).toHaveText("Connected");
  const id = await panel.getByLabel("Active brain").inputValue();
  await page.evaluate((brainId) => window.__memvault.emit("brain:health", { brainId, state: "offline", detail: null, protocol: null }), id);
  await expect(panel.getByTestId("brain-status")).toHaveText("Offline");

  await panel.getByLabel("Selected brains").check();
  await expect(panel.getByTestId("brain-scope-brain")).toHaveCount(2);
  await expect(panel.getByTestId("brain-scope-health").first()).toBeVisible();
});
