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

describe("privilege boundary lint", () => {
  it("bans @tauri-apps/api/core outside src/ipc", async () => {
    const src = `import { invoke } from "@tauri-apps/api/core";\nexport const x = invoke;\n`;
    expect(await rules(src, "src/foo.ts")).toContain("no-restricted-imports");
    const svelteSrc = `<script lang="ts">\n${src}</script>\n`;
    expect(await rules(svelteSrc, "src/App.svelte")).toContain("no-restricted-imports");
  });

  it("allows @tauri-apps/api inside src/ipc", async () => {
    const src = `import { invoke } from "@tauri-apps/api/core";\nexport const x = invoke;\n`;
    expect(await rules(src, "src/ipc/vault.ts")).not.toContain("no-restricted-imports");
  });

  it("bans plugin-* everywhere including src/ipc", async () => {
    const src = `import { check } from "@tauri-apps/plugin-updater";\nexport const x = check;\n`;
    expect(await rules(src, "src/ipc/update.ts")).toContain("no-restricted-imports");
    expect(await rules(src, "src/foo.ts")).toContain("no-restricted-imports");
  });

  it("bans fetch, XMLHttpRequest, WebSocket in src", async () => {
    for (const g of ["fetch('x')", "new XMLHttpRequest()", "new WebSocket('x')"]) {
      expect(await rules(`export const x = ${g};\n`, "src/foo.ts")).toContain("no-restricted-globals");
    }
  });
});
