import fs from "node:fs";
import { createRequire } from "node:module";
import { defineConfig, type Plugin } from "vite";
import { svelte } from "@sveltejs/vite-plugin-svelte";

const VIRTUAL_GHOSTTY_WASM = "virtual:ghostty-vt-wasm-b64";
const RESOLVED_GHOSTTY_WASM = `\0${VIRTUAL_GHOSTTY_WASM}`;

export function ghosttyWasmPlugin(): Plugin {
  return {
    name: "lattice-ghostty-wasm-b64",
    resolveId(id) {
      if (id === VIRTUAL_GHOSTTY_WASM) return RESOLVED_GHOSTTY_WASM;
      return null;
    },
    load(id) {
      if (id !== RESOLVED_GHOSTTY_WASM) return null;
      const require = createRequire(import.meta.url);
      const wasmPath = require.resolve("ghostty-web/ghostty-vt.wasm");
      const b64 = fs.readFileSync(wasmPath, "base64");
      return `export default ${JSON.stringify(b64)};`;
    },
  };
}

export default defineConfig({
  plugins: [svelte(), ghosttyWasmPlugin()],
  clearScreen: false,
  server: { port: 1420, strictPort: true },
  build: { target: "safari15", outDir: "dist", sourcemap: false },
});
