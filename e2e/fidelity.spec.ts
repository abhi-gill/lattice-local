// Live Preview fidelity matrix, WebKit layer: the same table as the vitest layer
// (e2e/fidelity/matrix.data.ts) driven by the real keyboard and mouse against the harness app.
import { expect, test, type Page } from "@playwright/test";
import { FIDELITY_MATRIX, LONG_DOC, resolvePos, type Expect, type MatrixRow, type Step } from "./fidelity/matrix.data";
import { makeLongDoc } from "../scripts/make-long-doc.mjs";

const BOM = "﻿";

declare global {
  interface Window {
    __copied?: string;
  }
}

async function openNote(page: Page, name: string, text: string) {
  await page.addInitScript(
    ([n, t]) => {
      window.__SEED__ = [{ path: `Notes/${n}`, text: t }];
    },
    [name, text],
  );
  await page.goto("/harness.html");
  await page.getByRole("button", { name: "Open vault" }).click();
  await page.getByRole("treeitem", { name: "Notes", exact: true }).click();
  await page.getByRole("treeitem", { name, exact: true }).click();
  await expect(page.locator(".cm-content")).toBeVisible();
  // Record what the editor puts on the clipboard (works whether or not WebKit grants clipboard access).
  await page.evaluate(() => {
    document.addEventListener("copy", (e) => {
      window.__copied = e.clipboardData?.getData("text/plain") ?? "";
    });
  });
}

const cm = (page: Page) => page.evaluate(() => window.__cm.state());
const frame = (page: Page) => page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(() => r(null)))));
const mem = (page: Page, name: string) => page.evaluate((n) => window.__memvault.text(`Notes/${n}`), name);
const writes = (page: Page) => page.evaluate(() => window.__memvault.writeCount());

function diskText(row: MatrixRow): string {
  const body = row.eol === "crlf" ? row.doc.replace(/\n/g, "\r\n") : row.doc;
  return (row.bom ? BOM : "") + body;
}

async function runStep(page: Page, row: MatrixRow, step: Step): Promise<void> {
  const doc = row.doc;
  switch (step.type) {
    case "none":
      break;
    case "caret": {
      const at = resolvePos(doc, step.at);
      await page.evaluate((a) => window.__cm.setSelection(a), at);
      break;
    }
    case "select": {
      const a = resolvePos(doc, step.anchor);
      const h = resolvePos(doc, step.head);
      await page.evaluate(([x, y]) => window.__cm.setSelection(x, y), [a, h]);
      break;
    }
    case "key":
      for (let i = 0; i < (step.times ?? 1); i++) {
        await page.keyboard.press(step.key);
        await frame(page);
      }
      break;
    case "click":
      await page.locator(step.selector).first().click();
      break;
    case "copy":
      await page.evaluate(() => (window.__copied = undefined));
      await page.keyboard.press("Meta+KeyC");
      await expect.poll(() => page.evaluate(() => window.__copied)).not.toBeUndefined();
      break;
  }
  await frame(page);
}

async function check(page: Page, row: MatrixRow, e: Expect): Promise<void> {
  const text = () => page.locator(".cm-content").evaluate((el) => el.textContent ?? "");
  for (const m of e.hiddenMarkers ?? []) await expect.poll(text, `hidden ${JSON.stringify(m)}`).not.toContain(m);
  for (const m of e.revealedMarkers ?? []) await expect.poll(text, `revealed ${JSON.stringify(m)}`).toContain(m);
  if (e.docAfter !== undefined) expect((await cm(page)).doc).toBe(e.docAfter);
  if (e.selectionAfter) {
    const s = await cm(page);
    expect({ from: Math.min(s.from, s.to), to: Math.max(s.from, s.to) }).toEqual(e.selectionAfter);
  }
  if (e.clipboardText !== undefined) {
    const got = await page.evaluate(() => window.__copied);
    expect((got ?? "").replace(/\r\n/g, "\n")).toBe(e.clipboardText);
    if (row.eol === "crlf" && e.clipboardText.includes("\n")) expect(got).toContain("\r\n");
  }
  for (const d of e.dom ?? []) await expect(page.locator(d.selector), d.selector).toHaveCount(d.count);
}

for (const row of FIDELITY_MATRIX) {
  test(`fidelity: ${row.id} (${row.construct})`, async ({ page }) => {
    const errors: string[] = [];
    page.on("pageerror", (err) => errors.push(err.message));
    await openNote(page, "Fidelity.md", diskText(row));
    await page.locator(".cm-content").focus();
    const start = resolvePos(row.doc, row.caret ?? { find: "END" });
    await page.evaluate((a) => window.__cm.setSelection(a), start);
    await frame(page);
    expect((await cm(page)).doc).toBe(row.doc);

    // Steps are sequential; a doc-editing key step is followed only by explicit caret steps (see data).
    const steps = row.steps.filter((s) => s.layer !== "state");
    for (const [i, step] of steps.entries()) {
      await test.step(`${i}: ${step.type}${"key" in step ? " " + step.key : ""}`, async () => {
        if (step.type !== "key" && step.type !== "copy") {
          // an earlier editing step changed the doc: restore it so the table's positions stay valid
          if ((await cm(page)).doc !== row.doc) await page.evaluate((d) => window.__cm.setDoc(d), row.doc);
        }
        await runStep(page, row, step);
        await check(page, row, step.expect);
      });
    }
    expect(errors).toEqual([]);
  });
}

for (const id of ["strong", "strong-crlf", "strong-bom"]) {
  test(`fidelity: invariant - caret, selection and copy never write the file (${id})`, async ({ page }) => {
    const row = FIDELITY_MATRIX.find((r) => r.id === id)!;
    await openNote(page, "Bytes.md", diskText(row));
    await page.locator(".cm-content").focus();
    for (const step of row.steps) {
      if (step.layer === "state" || step.type === "key" || step.type === "click") continue;
      await runStep(page, row, step);
    }
    await page.waitForTimeout(2500);
    expect(await writes(page)).toBe(0);
    expect(await mem(page, "Bytes.md")).toBe(diskText(row));
  });
}

test.describe("fidelity: long document (10,000 lines)", () => {
  const doc = makeLongDoc(LONG_DOC.lines);
  const strip = (s: string) =>
    s
      .replace(/\[\[[^\]|]*\|/g, "")
      .replace(/\(http[^)]*\)/g, "")
      .replace(/[\[\]*#`>|=~\s\u2022\u2610\u2611-]/g, "");

  for (const pos of LONG_DOC.positions) {
    test(`scroll to ${pos.id}: virtualized, correct top line, no errors, no write`, async ({ page }) => {
      const errors: string[] = [];
      page.on("pageerror", (err) => errors.push(err.message));
      await openNote(page, "Long.md", doc + "\n");
      const scroller = page.locator(".cm-scroller");
      for (let i = 0; i < 4; i++) {
        await scroller.evaluate((el, f) => el.scrollTo(0, f * (el.scrollHeight - el.clientHeight)), pos.fraction);
        await page.waitForTimeout(120);
      }
      await page.mouse.move(400, 300);
      await page.mouse.wheel(0, pos.fraction === 1 ? 0 : 1);
      await page.waitForTimeout(150);

      // The editor itself must scroll (regression: the mount grew to the document height and clipped it).
      const scrolled = await scroller.evaluate((el) => ({ top: el.scrollTop, room: el.scrollHeight - el.clientHeight }));
      expect(scrolled.room).toBeGreaterThan(10000);
      if (pos.fraction > 0) expect(scrolled.top).toBeGreaterThan(1000);

      const lines = page.locator(".cm-content .cm-line");
      const n = await lines.count();
      expect(n).toBeGreaterThan(5);
      expect(n).toBeLessThan(LONG_DOC.maxDomLines);

      // The first rendered line is the right source line, and its rendered text matches the source
      // once hidden markers are ignored (render fidelity at depth, not only at the top).
      const info = await page.evaluate(() => {
        const sc = document.querySelector<HTMLElement>(".cm-scroller")!;
        const top = sc.getBoundingClientRect().top;
        const els = Array.from(document.querySelectorAll<HTMLElement>(".cm-content .cm-line"));
        const idx = els.findIndex((el) => el.getBoundingClientRect().bottom > top + 1);
        const t = window.__cm.lineAt(idx);
        return { number: t.number, text: t.text, dom: els[idx].textContent ?? "", last: window.__cm.lineAt(els.length - 1).number };
      });
      expect(strip(info.dom)).toBe(strip(info.text));
      if (pos.fraction === 0) expect(info.number).toBeLessThan(3);
      if (pos.fraction === 1) expect(info.last).toBe(LONG_DOC.lines + 1); // trailing newline adds an empty last line
      if (pos.fraction === 0.5) {
        expect(info.number).toBeGreaterThan(LONG_DOC.lines * 0.3);
        expect(info.number).toBeLessThan(LONG_DOC.lines * 0.7);
      }
      expect(errors).toEqual([]);
      expect(await writes(page)).toBe(0);
    });
  }
});
