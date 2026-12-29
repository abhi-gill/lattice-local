// Phase 1 exit gate, WebKit layer (plan 01-27): nothing writes unless the user edits, edits are
// local to the edited range, and the performance budgets hold. Budgets are constants so CI can tune
// them, but a failing budget fails the gate.
const OPEN_10K_MS = 2000;
const P95_KEYSTROKE_MS = 50;
const SCROLL_FRAME_MS = 50;
const TREE_5K_MS = 1500;

import { expect, test, type Page } from "@playwright/test";
import { makeLongDoc } from "../scripts/make-long-doc.mjs";

const MOD = process.platform === "darwin" ? "Meta" : "Control";
const BOM = "﻿";

interface Seed {
  path: string;
  text: string;
}

async function boot(page: Page, seed: Seed[], extra?: () => void) {
  await page.addInitScript((s) => {
    window.__SEED__ = s;
    // A reload after the first launch reopens the vault, like an app restart would.
    if (sessionStorage.getItem("lattice-e2e-reopen")) window.__REOPEN__ = "/mock/vault";
  }, seed);
  if (extra) await page.addInitScript(extra);
  await page.goto("/harness.html");
}

const mem = (page: Page, p: string) => page.evaluate((x) => window.__memvault.text(x), p);
const writes = (page: Page) => page.evaluate(() => window.__memvault.writeCount());
const frame = (page: Page) => page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(() => r(null)))));

/** Common prefix/suffix diff: the changed middle of each side. */
function diff(before: string, after: string) {
  let p = 0;
  while (p < before.length && p < after.length && before[p] === after[p]) p++;
  let s = 0;
  while (s < before.length - p && s < after.length - p && before[before.length - 1 - s] === after[after.length - 1 - s]) s++;
  return { removed: before.slice(p, before.length - s), added: after.slice(p, after.length - s) };
}

function mixedNotes(): Seed[] {
  const out: Seed[] = [];
  for (let i = 0; i < 30; i++) {
    const n = String(i).padStart(2, "0");
    const path = `Notes/N${n}.md`;
    switch (i % 6) {
      case 0:
        out.push({ path, text: `# Note ${n}\n\nplain [[N${String((i + 1) % 30).padStart(2, "0")}]] body #tag${i}\n` });
        break;
      case 1:
        out.push({ path, text: `# Note ${n}\r\n\r\nCRLF body with **bold**\r\n` });
        break;
      case 2:
        out.push({ path, text: `${BOM}# Note ${n}\n\nBOM body\n` });
        break;
      case 3:
        out.push({ path, text: `---\ntype: meeting   # why\ntags: ["a", 'b']\nn: ${i}\n---\n# Note ${n}\n\nfrontmatter body\n` });
        break;
      case 4:
        out.push({ path, text: `---\nby: {{AGENT_SLUG}}/opus\n---\nbody ${n} (invalid YAML)\n` });
        break;
      default:
        out.push({ path, text: `mixed ${n}\r\nsecond line\nthird line\r\n` });
    }
  }
  return out;
}

test("no-write sweep: viewing, navigating and restoring layout write nothing", async ({ page }) => {
  test.setTimeout(180000);
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  await page.setViewportSize({ width: 1400, height: 1800 });
  const seed = mixedNotes();
  await boot(page, seed);
  await page.getByRole("button", { name: "Open vault" }).click();
  await page.getByRole("treeitem", { name: "Notes", exact: true }).click();
  await expect(page.getByRole("treeitem", { name: "N00.md", exact: true })).toBeVisible();

  // Open every note via the explorer; toggle source/live/reading on each; the Properties panel is open for them.
  for (const s of seed) {
    const name = s.path.split("/")[1];
    await page.getByRole("treeitem", { name, exact: true }).click();
    await expect(page.locator(".cm-content").first()).toBeVisible();
    const mode = page.getByTestId("mode-toggle");
    if (await mode.isEnabled()) {
      await mode.click();
      await mode.click();
    }
    await page.getByTestId("reading-toggle").first().click();
    await page.getByTestId("reading-toggle").first().click();
  }

  // Switch tabs in a loop.
  const tabs = page.getByTestId("tab");
  const tabCount = await tabs.count();
  expect(tabCount).toBeGreaterThan(0);
  for (let round = 0; round < 2; round++) for (let i = 0; i < tabCount; i++) await tabs.nth(i).click();

  // Properties panel on a valid and an invalid-YAML note.
  await page.getByRole("treeitem", { name: "N03.md", exact: true }).click();
  await expect(page.getByTestId("properties-panel")).toBeVisible();
  await page.getByRole("treeitem", { name: "N04.md", exact: true }).click();
  await expect(page.getByTestId("properties-panel")).toBeVisible();
  const toggle = page.getByTestId("properties-toggle");
  if (await toggle.count()) {
    await toggle.first().click();
    await toggle.first().click();
  }

  // Split and close panes.
  await page.getByTestId("split-right").first().click();
  await expect(page.getByTestId("pane")).toHaveCount(2);
  const second = page.getByTestId("pane").nth(1);
  while ((await second.getByTestId("tab-close").count()) > 0 && (await page.getByTestId("pane").count()) === 2) {
    await second.getByTestId("tab-close").first().click();
  }

  // Search, switcher, history, bookmark.
  await page.getByRole("treeitem", { name: "N00.md", exact: true }).click();
  await page.keyboard.press(`${MOD}+Shift+f`);
  await page.getByTestId("search-input").fill("body");
  await expect(page.getByTestId("search-summary")).toBeVisible();
  await page.keyboard.press(`${MOD}+o`);
  await expect(page.getByRole("dialog", { name: "Quick switcher" })).toBeVisible();
  await page.keyboard.type("N0");
  await page.keyboard.press("Escape");
  await page.keyboard.press(`${MOD}+p`);
  await page.keyboard.type("File recovery");
  await page.keyboard.press("Enter");
  await expect(page.getByRole("dialog", { name: "Version history" })).toBeVisible();
  await page.keyboard.press("Escape");
  await page.keyboard.press(`${MOD}+p`);
  await page.keyboard.type("Bookmark current file");
  await page.keyboard.press("Enter");

  // Restore layout through a restart.
  await page.waitForTimeout(900);
  await page.evaluate(() => sessionStorage.setItem("lattice-e2e-reopen", "1"));
  await page.reload();
  await expect(page.locator(".cm-content").first()).toBeVisible();

  await page.waitForTimeout(2800); // longer than the autosave debounce
  expect(await writes(page)).toBe(0);
  for (const s of seed) expect(await mem(page, s.path) === s.text, `seed ${s.path.length}`).toBe(true);
  expect(errors).toEqual([]);
});

test("edit locality: one typed character changes exactly one character on disk", async ({ page }) => {
  test.setTimeout(90000);
  const seed = mixedNotes().filter((_, i) => i < 5); // LF, CRLF, BOM, frontmatter, invalid YAML
  await boot(page, seed);
  await page.getByRole("button", { name: "Open vault" }).click();
  await page.getByRole("treeitem", { name: "Notes", exact: true }).click();
  for (const s of seed) {
    const name = s.path.split("/")[1];
    await page.getByRole("treeitem", { name, exact: true }).click();
    await page.locator(".cm-content").first().click();
    await page.evaluate(() => {
      const len = window.__cm.state().doc.length;
      window.__cm.setSelection(len);
    });
    await page.keyboard.type("Q");
    await page.waitForTimeout(2600);
    const after = await mem(page, s.path);
    const d = diff(s.text, after);
    expect(d.removed, `removed ${s.path.length}`).toBe("");
    expect(d.added, `added ${s.path.length}`).toBe("Q");
  }
});

test.describe("performance budgets", () => {
  test("10,000-line note: open, keystroke p95 and scrolling", async ({ page }) => {
    test.setTimeout(120000);
    const errors: string[] = [];
    page.on("pageerror", (e) => errors.push(e.message));
    await boot(page, [{ path: "Long.md", text: makeLongDoc(10000) + "\n" }]);
    await page.getByRole("button", { name: "Open vault" }).click();
    await expect(page.getByRole("treeitem", { name: "Long.md", exact: true })).toBeVisible();

    await page.evaluate(() => document.addEventListener("click", () => ((window as unknown as { __t0: number }).__t0 = performance.now()), true));
    await page.getByRole("treeitem", { name: "Long.md", exact: true }).click();
    const done = await page.waitForFunction(() => (document.querySelector(".cm-line")?.textContent ? performance.now() : false));
    const openMs = (await done.jsonValue()) as number - (await page.evaluate(() => (window as unknown as { __t0: number }).__t0));
    console.log(`perf: open 10k lines = ${openMs.toFixed(0)} ms (budget ${OPEN_10K_MS})`);
    expect(openMs).toBeLessThan(OPEN_10K_MS);

    // Keystroke latency: keydown to the next animation frame.
    await page.locator(".cm-content").click();
    await page.evaluate(() => {
      const w = window as unknown as { __lat: number[] };
      w.__lat = [];
      document.addEventListener(
        "keydown",
        () => {
          const t0 = performance.now();
          requestAnimationFrame(() => w.__lat.push(performance.now() - t0));
        },
        true,
      );
    });
    for (let i = 0; i < 100; i++) {
      await page.keyboard.type("a");
      await frame(page);
    }
    const lat = await page.evaluate(() => (window as unknown as { __lat: number[] }).__lat);
    expect(lat.length).toBeGreaterThanOrEqual(95);
    const sorted = [...lat].sort((a, b) => a - b);
    const p95 = sorted[Math.min(sorted.length - 1, Math.ceil(sorted.length * 0.95) - 1)];
    console.log(`perf: keystroke p95 = ${p95.toFixed(1)} ms over ${lat.length} keys (budget ${P95_KEYSTROKE_MS})`);
    expect(p95).toBeLessThan(P95_KEYSTROKE_MS);

    // Scroll end to end with 40 wheel steps; track the longest animation-frame gap.
    await page.evaluate(() => {
      const w = window as unknown as { __maxGap: number; __stop: boolean };
      w.__maxGap = 0;
      w.__stop = false;
      let last = performance.now();
      const loop = () => {
        const now = performance.now();
        w.__maxGap = Math.max(w.__maxGap, now - last);
        last = now;
        if (!w.__stop) requestAnimationFrame(loop);
      };
      requestAnimationFrame(loop);
    });
    const box = await page.locator(".cm-scroller").first().boundingBox();
    await page.mouse.move(box!.x + box!.width / 2, box!.y + box!.height / 2);
    for (let i = 0; i < 40; i++) {
      await page.mouse.wheel(0, 40000);
      await frame(page);
    }
    const gap = await page.evaluate(() => {
      const w = window as unknown as { __maxGap: number; __stop: boolean };
      w.__stop = true;
      return w.__maxGap;
    });
    const scrolled = await page.locator(".cm-scroller").first().evaluate((el) => el.scrollTop);
    console.log(`perf: scroll longest frame gap = ${gap.toFixed(0)} ms (budget ${SCROLL_FRAME_MS * 4}), scrollTop=${scrolled.toFixed(0)}`);
    expect(scrolled).toBeGreaterThan(0);
    expect(gap).toBeLessThan(SCROLL_FRAME_MS * 4);
    expect(errors).toEqual([]);
  });

  test("5,000-note vault tree paints within budget with bounded DOM", async ({ page }) => {
    test.setTimeout(60000);
    // Link-free bodies: the harness's MOCK index resolves links quadratically (test-only); the real index
    // is Rust and its budget is asserted by vault-index/tests/real_vault.rs.
    const seed: Seed[] = [];
    for (let i = 0; i < 5000; i++) seed.push({ path: `Big/Note ${String(i).padStart(4, "0")}.md`, text: `body ${i}\n` });
    await boot(page, seed);
    // t0 is the FIRST click (Open vault); the second click expands the 5,000-child folder (worst case).
    await page.evaluate(() =>
      document.addEventListener("click", () => {
        const w = window as unknown as { __t0?: number };
        w.__t0 ??= performance.now();
      }, true),
    );
    await page.getByRole("button", { name: "Open vault" }).click();
    await page.getByRole("treeitem", { name: "Big", exact: true }).click();
    const done = await page.waitForFunction(() => (document.querySelectorAll('[role="treeitem"]').length > 5 ? performance.now() : false));
    const t = await page.evaluate(() => (window as unknown as { __t0: number }).__t0);
    const paintMs = ((await done.jsonValue()) as number) - t;
    const rows = await page.getByRole("treeitem").count();
    console.log(`perf: 5000-note tree first paint = ${paintMs.toFixed(0)} ms (budget ${TREE_5K_MS}), DOM rows = ${rows}`);
    expect(paintMs).toBeLessThan(TREE_5K_MS);
    expect(rows).toBeLessThan(100);
  });
});
