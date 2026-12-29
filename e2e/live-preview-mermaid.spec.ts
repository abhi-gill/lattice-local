import fs from "node:fs";
import { test, expect, type Page } from "@playwright/test";

const conf = JSON.parse(fs.readFileSync("src-tauri/tauri.conf.json", "utf8"));
// The shipping CSP, unchanged, except the dev harness needs same-origin fetches and the Vite HMR socket.
const csp = Object.entries({ ...conf.app.security.csp, "connect-src": "'self' ws://localhost:1420" })
  .map(([k, v]) => `${k} ${v}`)
  .join("; ");

const NOTE = [
  "intro",
  "",
  "```mermaid",
  "graph TD",
  "  A[Start] --> B[End]",
  "```",
  "",
  "```mermaid",
  "this is ((( not a diagram",
  "```",
  "",
  "```js",
  "const x = 1;",
  "```",
  "",
  "end",
].join("\n");

async function open(page: Page) {
  await page.route("**/harness.html", async (route) => {
    const res = await route.fetch();
    await route.fulfill({ response: res, headers: { ...res.headers(), "content-security-policy": csp } });
  });
  await page.addInitScript((note) => {
    (window as unknown as { __violations: string[] }).__violations = [];
    document.addEventListener("securitypolicyviolation", (e) => {
      (window as unknown as { __violations: string[] }).__violations.push(`${e.violatedDirective} ${e.blockedURI}`);
    });
    window.__SEED__ = [{ path: "Notes/Mer.md", text: note }];
  }, NOTE);
  await page.goto("/harness.html");
  await page.getByRole("button", { name: "Open vault" }).click();
  await page.getByRole("treeitem", { name: "Notes", exact: true }).click();
  await page.getByRole("treeitem", { name: "Mer.md", exact: true }).click();
  await expect(page.locator(".cm-content")).toBeVisible();
  await page.locator(".cm-content").click();
  await page.keyboard.press("Meta+ArrowUp");
}

test("a mermaid fence renders an svg under the shipping CSP with no off-origin requests", async ({ page }) => {
  const requests: string[] = [];
  page.on("request", (r) => requests.push(r.url()));
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  await open(page);
  const ready = page.locator(".cm-mermaid[data-state='ready']");
  await expect(ready).toHaveCount(1, { timeout: 20000 });
  await expect(ready.locator("svg")).toHaveCount(1);
  await expect(ready).toContainText("Start");
  // Invalid diagram falls back to its raw code; the js fence stays plain code.
  const bad = page.locator(".cm-mermaid[data-state='error']");
  await expect(bad).toHaveCount(1, { timeout: 20000 });
  await expect(bad.locator("pre code")).toHaveText("this is ((( not a diagram");
  await expect(page.locator(".cm-line.cm-codeblock", { hasText: "const x" })).toHaveCount(1);
  expect(await page.evaluate(() => (window as unknown as { __violations: string[] }).__violations)).toEqual([]);
  const offOrigin = requests.filter((u) => !/^(http:\/\/localhost:1420|data:|blob:|about:)/.test(u));
  expect(offOrigin).toEqual([]);
  expect(errors).toEqual([]);
  // Prove the CSP was really enforced: an inline script must be blocked by script-src 'self'.
  const ran = await page.evaluate(() => {
    const el = document.createElement("script");
    el.textContent = "window.__inlineRan = true";
    document.head.appendChild(el);
    return (window as unknown as { __inlineRan?: boolean }).__inlineRan === true;
  });
  expect(ran).toBe(false);
});

test("touching the diagram reveals its source; moving away re-renders; never writes", async ({ page }) => {
  await open(page);
  await expect(page.locator(".cm-mermaid[data-state='ready']")).toHaveCount(1, { timeout: 20000 });
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("ArrowDown");
  await expect(page.locator(".cm-line", { hasText: "A[Start] --> B[End]" })).toBeVisible();
  await expect(page.locator(".cm-mermaid[data-state='ready']")).toHaveCount(0);
  await page.keyboard.press("Meta+ArrowUp");
  await expect(page.locator(".cm-mermaid[data-state='ready']")).toHaveCount(1, { timeout: 20000 });
  await page.waitForTimeout(2500);
  expect(await page.evaluate(() => window.__memvault.writeCount())).toBe(0);
  expect(await page.evaluate(() => window.__memvault.text("Notes/Mer.md"))).toBe(NOTE);
});
