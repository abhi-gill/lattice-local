// @vitest-environment node
import { describe, it, expect } from "vitest";
import { ESLint } from "eslint";
import path from "node:path";

const root = path.resolve(__dirname, "../..");
const eslint = new ESLint({ cwd: root, overrideConfigFile: path.join(root, "eslint.config.js") });

async function rules(code: string, file: string): Promise<string[]> {
  const [res] = await eslint.lintText(code, { filePath: path.join(root, file) });
  return res.messages.map((m) => m.ruleId ?? "parse-error");
}

describe("XSS sink bans (L-09)", () => {
  it("flags innerHTML assignment", async () => {
    const src = `export function f(el: HTMLElement, x: string) { el.innerHTML = x; }\n`;
    expect(await rules(src, "src/foo.ts")).toContain("no-restricted-properties");
  });

  it("flags insertAdjacentHTML", async () => {
    const src = `export function f(el: HTMLElement, x: string) { el.insertAdjacentHTML("beforeend", x); }\n`;
    expect(await rules(src, "src/foo.ts")).toContain("no-restricted-properties");
  });

  it("flags {@html} in svelte", async () => {
    const src = `<script lang="ts">\n  let x = "a";\n</script>\n{@html x}\n`;
    expect(await rules(src, "src/Widget.svelte")).toContain("svelte/no-at-html-tags");
  });
});

describe("src/testing mock allowance", () => {
  it("bans tauri mocks outside src/testing but allows them inside", async () => {
    const src = `import { mockIPC } from "@tauri-apps/api/mocks";\nexport const x = mockIPC;\n`;
    expect(await rules(src, "src/foo.ts")).toContain("no-restricted-imports");
    expect(await rules(src, "src/testing/mock-ipc.ts")).not.toContain("no-restricted-imports");
  });

  it("still bans plugin-fs in src/testing", async () => {
    const src = `import { readFile } from "@tauri-apps/plugin-fs";\nexport const x = readFile;\n`;
    expect(await rules(src, "src/testing/mock-ipc.ts")).toContain("no-restricted-imports");
  });
});
