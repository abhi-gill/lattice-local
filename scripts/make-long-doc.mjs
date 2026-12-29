// Deterministic markdown generator for perf/fidelity tests.
// Usage: node scripts/make-long-doc.mjs <lines> <out>   (default 10000 lines)
import fs from "node:fs";

import { fileURLToPath } from "node:url";

/** Deterministic markdown document of exactly `lines` lines (no trailing newline). */
export function makeLongDoc(lines) {
  const rows = [];
  let n = 0;
  while (rows.length < lines) {
    const i = n++;
    rows.push(`## Section ${i}`);
    rows.push(`Paragraph ${i} with **bold**, *italic*, \`code\`, a [[Note ${i % 50}]] link and #tag${i % 20} ^b${i}`);
    rows.push(`- item ${i} [[Note ${(i + 1) % 50}|alias]]`);
    rows.push(`- [ ] task ${i}`);
    rows.push("");
    if (i % 5 === 0) {
      rows.push("| a | b |", "|---|---|", `| ${i} | [[Note ${i % 50}]] |`, "");
    }
    if (i % 7 === 0) {
      rows.push("> [!note] Callout " + i, "> body text", "");
    }
    if (i % 11 === 0) {
      rows.push("```ts", `const x${i} = ${i}; // [[not a link]]`, "```", "");
    }
  }
  return rows.slice(0, lines).join("\n");
}

// CLI entry only: importing this module has no side effects.
if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  const lines = Number(process.argv[2] ?? 10000);
  const out = process.argv[3] ?? "long-doc.md";
  if (!Number.isInteger(lines) || lines < 1) {
    console.error("lines must be a positive integer");
    process.exit(1);
  }
  fs.writeFileSync(out, makeLongDoc(lines) + "\n");
}
