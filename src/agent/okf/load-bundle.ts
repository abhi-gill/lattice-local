// Vault -> LintInput over the read-only AgentIO seam (vault_tree + rawRead only; no Node, no writes).
// Bounded-concurrency reads with event-loop yields keep a large vault from freezing the UI. The engine
// (lintVault) stays a pure function, so moving this behind a Web Worker later is mechanical.
import type { AgentIO } from "../io";
import type { LintInput } from "./lint";
import { JOBS_FILE, LintConfigError, RC_FILE, parseLintConfig, selectBundle } from "./scope";

export const DEFAULT_CONCURRENCY = 8;
const YIELD_EVERY = 32;

export interface LoadedLintInput extends LintInput {
  /** Candidate .md files whose read yielded no text (non-UTF-8 or vanished): skipped, not fatal. */
  skippedNotUtf8: number;
}

const yieldToLoop = (): Promise<void> => new Promise((r) => setTimeout(r, 0));

export async function loadLintInput(
  io: AgentIO,
  now: Date,
  opts: { concurrency?: number } = {},
): Promise<LoadedLintInput> {
  const concurrency = Math.max(1, Math.floor(opts.concurrency ?? DEFAULT_CONCURRENCY));
  // Dotfiles are hidden from the tree listing, so both config files are read by explicit path.
  const [jobsJson, okfLintRc] = await Promise.all([io.read(JOBS_FILE), io.read(RC_FILE)]);

  let excluded: (p: string) => boolean = () => false;
  try {
    excluded = parseLintConfig(jobsJson, okfLintRc).excluded;
  } catch (e) {
    // Config problems surface from lintVault with the oracle message; do not read the vault for them.
    if (e instanceof LintConfigError) return { files: [], jobsJson, okfLintRc, now, skippedNotUtf8: 0 };
    throw e;
  }

  // Excluded candidates are never read, but are still passed (empty content, never inspected) so the
  // engine's `excluded` count matches the oracle's.
  const all = selectBundle(io.list()).files.map((f) => f.relPath);
  const paths = all.filter((p) => !excluded(p));
  const skippedByScope = all.filter((p) => excluded(p));
  const files: { relPath: string; content: string }[] = skippedByScope.map((relPath) => ({ relPath, content: "" }));
  let skippedNotUtf8 = 0;
  let next = 0;
  let done = 0;
  const results: (string | null)[] = new Array<string | null>(paths.length).fill(null);

  async function worker(): Promise<void> {
    while (next < paths.length) {
      const i = next++;
      results[i] = await io.read(paths[i] as string);
      done++;
      if (done % YIELD_EVERY === 0) await yieldToLoop();
    }
  }
  await Promise.all(Array.from({ length: Math.min(concurrency, paths.length) }, worker));
  await yieldToLoop();

  paths.forEach((relPath, i) => {
    const content = results[i];
    if (content === null || content === undefined) skippedNotUtf8++;
    else files.push({ relPath, content });
  });
  return { files, jobsJson, okfLintRc, now, skippedNotUtf8 };
}
