import { test, expect } from "@playwright/test";
import { agentSeed } from "./helpers/agent-seed";

// AGNT-01..03 shell: the Agent panel in the right sidebar (sub-tabs are registered by later plans).
test.beforeEach(async ({ page }) => {
  const seed = agentSeed();
  await page.addInitScript((s) => {
    window.__SEED__ = s;
  }, seed);
  await page.goto("/harness.html");
  await page.getByRole("button", { name: "Open vault" }).click();
  await expect(page.getByRole("tab", { name: "Agent", exact: true })).toBeVisible();
});

test("agent panel is registered in the right sidebar", async ({ page }) => {
  await page.getByRole("tab", { name: "Agent", exact: true }).click();
  await expect(page.getByTestId("agent-panel")).toBeVisible();
  expect(await page.evaluate(() => window.__memvault.writeCount())).toBe(0);
});

test.describe("board", () => {
  const T1 = "PM/Alpha Board/_tasks/t-001-bootstrap-repo.md";
  const openBoard = async (page: import("@playwright/test").Page) => {
    await page.getByRole("tab", { name: "Agent", exact: true }).click();
    await page.getByTestId("agent-tab-board").click();
    await expect(page.getByTestId("board-view")).toBeVisible();
    await expect(page.getByTestId("ticket-T-001")).toBeVisible();
  };

  test("board renders columns, badges and inert hostile text", async ({ page }) => {
    await openBoard(page);
    await expect(page.getByTestId("board-view")).toContainText("Alpha Board");
    await expect(page.getByTestId("board-col-other")).toContainText("T-006");
    await expect(page.getByTestId("ticket-T-003")).toContainText("blocked");
    await expect(page.getByTestId("ticket-T-004")).toContainText("gated");
    await expect(page.getByTestId("ticket-T-005")).toContainText("delegated");
    await expect(page.getByTestId("board-view")).toContainText("SENTINEL-HOSTILE");
    expect(await page.locator("img[src='x']").count()).toBe(0);
  });

  test("board ticket click opens the note", async ({ page }) => {
    await openBoard(page);
    await page.getByTestId("ticket-T-001").click();
    await expect(page.locator('[data-testid="tab-title"]').filter({ hasText: "t-001-bootstrap-repo" })).toBeVisible();
  });

  test("board live-updates via rawRead and never writes", async ({ page }) => {
    await openBoard(page);
    const start = await page.evaluate(() => window.__memvault.writeCount());
    const before = await page.evaluate(
      () => Object.fromEntries(window.__memvault.paths().filter((p) => p.startsWith("PM/")).map((p) => [p, window.__memvault.text(p)])),
    );
    await expect(page.getByTestId("board-col-done")).toContainText("T-001");
    const changed = before[T1].replace("status: done", "status: todo");
    expect(changed).not.toBe(before[T1]);
    await page.evaluate(
      async ([p, t]) => {
        window.__memvault.seed(p, t);
        await window.__memvault.emit("vault:file-changed", { changes: [{ path: p, kind: "modified" }], overflow: false });
      },
      [T1, changed],
    );
    await expect(page.getByTestId("ticket-T-001")).toHaveAttribute("data-status", "todo");
    await expect(page.getByTestId("board-col-done")).toHaveCount(0);
    expect(await page.evaluate(() => window.__memvault.writeCount())).toBe(start);
    const after = await page.evaluate(
      () => Object.fromEntries(window.__memvault.paths().filter((p) => p.startsWith("PM/")).map((p) => [p, window.__memvault.text(p)])),
    );
    for (const p of Object.keys(before)) if (p !== T1) expect(after[p]).toBe(before[p]);
  });
});

test.describe("jobs", () => {
  const MAN = "_System/Runs/manifests.json";
  const openJobs = async (page: import("@playwright/test").Page) => {
    await page.getByRole("tab", { name: "Agent", exact: true }).click();
    await page.getByTestId("agent-tab-jobs").click();
    await expect(page.getByTestId("jobs-view")).toBeVisible();
    await expect(page.getByTestId("job-slack-sweep")).toBeVisible();
  };
  const emit = (page: import("@playwright/test").Page, p: string, t: string) =>
    page.evaluate(
      async ([path, text]) => {
        window.__memvault.seed(path, text);
        await window.__memvault.emit("vault:file-changed", { changes: [{ path, kind: "modified" }], overflow: false });
      },
      [p, t],
    );

  test("jobs shows states, never-run neutral, problems", async ({ page }) => {
    await openJobs(page);
    await expect(page.getByTestId("job-slack-sweep")).toHaveAttribute("data-state", "ok");
    await expect(page.getByTestId("job-ado-sync")).toContainText("never run");
    await expect(page.getByTestId("job-ado-sync")).toHaveAttribute("data-state", "never");
    await expect(page.getByTestId("job-hygiene-weekly")).toHaveAttribute("data-state", "overdue");
    expect(await page.locator("[role=alert]").count()).toBe(0);
    await expect(page.getByTestId("jobs-problems")).toContainText("orphan-job");
  });

  test("jobs timeline links only existing paths", async ({ page }) => {
    await openJobs(page);
    await expect(page.getByTestId("run-day")).toHaveCount(3);
    await expect(page.getByTestId("run-path-text").filter({ hasText: "../outside.md" })).toHaveCount(1);
    await expect(page.getByTestId("run-path-text").filter({ hasText: "gone-missing.md" })).toHaveCount(1);
    expect(await page.getByRole("button", { name: "../outside.md" }).count()).toBe(0);
    await page.getByTestId("run-path").filter({ hasText: "_System/Review/2026-10-24.md" }).first().click();
    await expect(page.locator('[data-testid="tab-title"]').filter({ hasText: "2026-10-24" })).toBeVisible();
  });

  test("jobs reviews show pending counts; no body or scope leakage", async ({ page }) => {
    await openJobs(page);
    await expect(page.getByTestId("review-2026-10-24")).toContainText("1 awaiting decision");
    await expect(page.getByTestId("review-2026-10-24-2")).not.toContainText("awaiting decision");
    const html = await page.content();
    expect(html).not.toContain("SENTINEL-JOBBODY");
    expect(html).not.toContain("SCOPE-SENTINEL-DO-NOT-RENDER");
  });

  test("jobs live-updates, keeps last good on malformed, never writes", async ({ page }) => {
    const errors: Error[] = [];
    page.on("pageerror", (e) => errors.push(e));
    await openJobs(page);
    const start = await page.evaluate(() => window.__memvault.writeCount());
    const orig = await page.evaluate((p) => window.__memvault.text(p), MAN);
    const doc = JSON.parse(orig);
    doc.runs.unshift({ job: "slack-sweep", at: "2026-10-26T03:31:00Z", created: [], modified: [], renamed: [] });
    await emit(page, MAN, JSON.stringify(doc));
    await expect(page.getByTestId("run-day")).toHaveCount(4);
    await emit(page, MAN, "{ not json");
    await expect(page.getByTestId("jobs-error-runs")).toContainText("Could not read runs");
    await expect(page.getByTestId("run-day")).toHaveCount(4);
    expect(errors).toHaveLength(0);
    expect(await page.evaluate(() => window.__memvault.writeCount())).toBe(start);
  });
});

test.describe("lint", () => {
  const ADO = "_System/Jobs/ado-sync.md";
  const openLint = async (page: import("@playwright/test").Page) => {
    await page.getByRole("tab", { name: "Agent", exact: true }).click();
    await page.getByTestId("agent-tab-lint").click();
    await expect(page.getByTestId("lint-view")).toBeVisible();
    await expect(page.getByTestId("lint-summary")).toContainText("error");
  };

  test("lint shows the frontmatter error natively and excludes PM/ and Runs", async ({ page }) => {
    await openLint(page);
    await expect(page.getByTestId("lint-summary")).toContainText(/1 error,/);
    const file = page.locator(`[data-testid="lint-file"][data-path="${ADO}"]`);
    await expect(file).toHaveCount(1);
    await expect(file).toContainText("frontmatter-parseable");
    await expect(file).toContainText("1:1");
    await expect(file).toContainText("Frontmatter could not be parsed as YAML:");
    await expect(page.locator('[data-testid="lint-file"][data-path^="PM/"]')).toHaveCount(0);
    await expect(page.locator('[data-testid="lint-file"][data-path^="_System/Runs/"]')).toHaveCount(0);
    const html = await page.content();
    expect(html).not.toContain("SENTINEL-HOSTILE");
    expect(html).not.toContain("SCOPE-SENTINEL-DO-NOT-RENDER");
    expect(await page.getByRole("button", { name: /fix|apply/i }).count()).toBe(0);
  });

  test("clicking a diagnostic opens the note", async ({ page }) => {
    await openLint(page);
    await page.locator(`[data-testid="lint-file"][data-path="${ADO}"] [data-testid="lint-row"]`).first().click();
    await expect(page.locator('[data-testid="tab-title"]').filter({ hasText: "ado-sync" })).toBeVisible();
  });

  test("stale indicator then re-run reflects the change; never writes", async ({ page }) => {
    await openLint(page);
    const start = await page.evaluate(() => window.__memvault.writeCount());
    const orig = await page.evaluate((p) => window.__memvault.text(p), ADO);
    const fixed = orig.replace(/^---\n[\s\S]*?\n---\n/, "---\ntype: job\n---\n");
    expect(fixed).not.toBe(orig);
    await page.evaluate(
      async ([p, t]) => {
        window.__memvault.seed(p, t);
        await window.__memvault.emit("vault:file-changed", { changes: [{ path: p, kind: "modified" }], overflow: false });
      },
      [ADO, fixed],
    );
    await expect(page.getByTestId("lint-stale")).toHaveText("Vault changed since last run");
    await page.getByTestId("lint-run").click();
    await expect(page.getByTestId("lint-stale")).toHaveCount(0);
    await expect(page.locator(`[data-testid="lint-file"][data-path="${ADO}"] >> text=frontmatter-parseable`)).toHaveCount(0);
    expect(await page.evaluate(() => window.__memvault.writeCount())).toBe(start);
  });
});

test.describe("control center", () => {
  const MOD = process.platform === "darwin" ? "Meta" : "Control";
  const runCommand = async (page: import("@playwright/test").Page, name: string) => {
    await page.keyboard.press(`${MOD}+p`);
    const pal = page.getByRole("dialog", { name: "Command palette" });
    await expect(pal).toBeVisible();
    await page.keyboard.type(name);
    await page.keyboard.press("Enter");
    await expect(pal).toHaveCount(0);
  };

  test("palette opens the aggregated control center; a ticket click closes it and opens the note", async ({ page }) => {
    const start = await page.evaluate(() => window.__memvault.writeCount());
    await runCommand(page, "Agent: open control center");
    const dlg = page.getByRole("dialog", { name: "Agent control center" });
    await expect(dlg).toBeVisible();
    await expect(dlg.getByTestId("board-view")).toBeVisible();
    await expect(dlg.getByTestId("jobs-view")).toBeVisible();
    await expect(dlg.getByTestId("lint-view")).toBeVisible();
    await dlg.getByTestId("ticket-T-001").click();
    await expect(dlg).toHaveCount(0);
    await expect(page.locator('[data-testid="tab-title"]').filter({ hasText: "t-001-bootstrap-repo" })).toBeVisible();
    expect(await page.evaluate(() => window.__memvault.writeCount())).toBe(start);
  });

  test("Agent: show lint reveals the Agent panel on the Lint tab", async ({ page }) => {
    const start = await page.evaluate(() => window.__memvault.writeCount());
    await runCommand(page, "Agent: show lint");
    await expect(page.getByTestId("agent-panel")).toBeVisible();
    await expect(page.getByTestId("agent-tab-lint")).toHaveAttribute("aria-selected", "true");
    await expect(page.getByTestId("lint-view")).toBeVisible();
    expect(await page.evaluate(() => window.__memvault.writeCount())).toBe(start);
  });
});
