import tseslint from "typescript-eslint";
import svelte from "eslint-plugin-svelte";
import svelteParser from "svelte-eslint-parser";

const pluginBan = {
  group: ["@tauri-apps/plugin-*"],
  message: "Tauri plugins are forbidden in the webview (D-04). Add a Rust command instead.",
};
const apiBan = {
  group: ["@tauri-apps/api", "@tauri-apps/api/*"],
  message: "Import @tauri-apps/api only inside src/ipc/ (D-07).",
};

const restrictedGlobals = ["fetch", "XMLHttpRequest", "WebSocket", "EventSource"].map((name) => ({
  name,
  message: "Network I/O belongs in Rust commands, not the webview (D-07).",
}));

export default tseslint.config(
  { ignores: ["dist/**", "dist-isolation/**", "src-tauri/**", "node_modules/**", "**/fixtures/**"] },
  ...tseslint.configs.recommended,
  ...svelte.configs["flat/recommended"],
  {
    files: ["**/*.svelte"],
    languageOptions: { parser: svelteParser, parserOptions: { parser: tseslint.parser } },
  },
  {
    files: ["**/*.svelte.ts"],
    languageOptions: { parser: svelteParser, parserOptions: { parser: tseslint.parser } },
  },
  {
    files: ["src/**/*.{ts,svelte}"],
    rules: {
      "no-restricted-imports": ["error", { patterns: [pluginBan, apiBan] }],
      "no-restricted-globals": ["error", ...restrictedGlobals],
      "no-restricted-properties": [
        "error",
        { object: "window", property: "__TAURI__", message: "Use src/ipc." },
        { object: "window", property: "__TAURI_INTERNALS__", message: "Use src/ipc." },
        ...["innerHTML", "outerHTML", "insertAdjacentHTML"].map((property) => ({
          property,
          message: "Use createElement + textContent; no HTML sinks (L-09)",
        })),
      ],
    },
  },
  {
    files: ["**/*.svelte"],
    rules: { "svelte/no-at-html-tags": "error" },
  },
  {
    // Test-mock harness may import @tauri-apps/api (mocks/event); plugin-* and XSS bans stay.
    files: ["src/testing/**/*.ts"],
    rules: {
      "no-restricted-imports": ["error", { patterns: [pluginBan] }],
    },
  },
  {
    // Lifts only the core/event bans; plugin-* stays banned.
    files: ["src/ipc/**/*.ts"],
    rules: {
      "no-restricted-imports": ["error", { patterns: [pluginBan] }],
    },
  },
  {
    // src/plugin-host/** — the obsidian-API compatibility shim layer (Phase 5, D-14).
    // Zone rules (none loosen the base src/** block, which still applies here):
    //  - @tauri-apps/* stays banned: plugin-host reaches Rust ONLY through src/ipc (D-04/D-07).
    //  - eval / new Function / require are forbidden in shim source (CSP forbids eval, D-02).
    //  - The innerHTML/outerHTML/insertAdjacentHTML and {@html} sink bans (L-09) continue to
    //    govern OUR shim code here (inherited from the base src/** + **/*.svelte blocks); they
    //    do NOT govern third-party plugin code, which runs in-realm (D-01) and is out of scope.
    //  - NOTE: moment/buffer must only ever be lazily imported inside plugin-wrapper scope;
    //    that is enforced in the later loader plan, not as a hard rule here.
    files: ["src/plugin-host/**/*.{ts,svelte}"],
    rules: {
      "no-restricted-imports": ["error", { patterns: [pluginBan, apiBan] }],
      "no-eval": "error",
      "no-implied-eval": "error",
      "no-new-func": "error",
      "no-restricted-syntax": [
        "error",
        {
          selector: "CallExpression[callee.name='require']",
          message: "No require() in plugin-host shim source; the loader brokers modules (D-02).",
        },
      ],
    },
  },
);
