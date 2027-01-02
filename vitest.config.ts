import { defineConfig } from "vitest/config";
import { svelte } from "@sveltejs/vite-plugin-svelte";
import { ghosttyWasmPlugin } from "./vite.config";

export default defineConfig({
  plugins: [svelte(), ghosttyWasmPlugin()],
  resolve: { conditions: ["browser"] },
  test: {
    environment: "jsdom",
    setupFiles: ["src/testing/jsdom-setup.ts"],
    include: ["src/**/*.test.ts", "tests/**/*.test.ts"],
  },
});
