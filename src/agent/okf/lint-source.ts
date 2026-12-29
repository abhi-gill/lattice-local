// Lazy AgentSource for the Lint tab. Linting the whole vault is heavy, so the store's load() is cheap:
// it never lints. The view runs lint on first display / on demand (runLint) and stores the result; any
// later interested change only marks it stale (no auto re-lint per keystroke). Nothing is ever logged.
import type { AgentIO } from "../io";
import type { AgentSource, AgentStore } from "../store.svelte";
import { lintVault, type LintResult } from "./lint";
import { loadLintInput } from "./load-bundle";
import { JOBS_FILE, LintConfigError, RC_FILE } from "./scope";

export interface LintState {
  result: LintResult | null;
  ranAt: number | null;
  stale: boolean;
  /** Oracle config message (LintConfigError) or a generic string; never a stack or file content. */
  error?: string;
}

export const LINT_ERROR = "could not run lint";

export function isLintPath(p: string): boolean {
  return p.toLowerCase().endsWith(".md") || p === JOBS_FILE || p === RC_FILE;
}

/** Run the full lint now. Config errors become {error}; the previous result is not carried over. */
export async function runLintState(io: AgentIO, now: Date = new Date()): Promise<LintState> {
  try {
    const input = await loadLintInput(io, now);
    const result = lintVault(input);
    result.skippedNotUtf8 = input.skippedNotUtf8;
    return { result, ranAt: now.getTime(), stale: false };
  } catch (e) {
    return {
      result: null,
      ranAt: now.getTime(),
      stale: false,
      error: e instanceof LintConfigError ? e.message : LINT_ERROR,
    };
  }
}

/** Run lint and publish the state to the store so the shared stale tracking applies. */
export async function runLint(store: Pick<AgentStore, "set">, io: AgentIO): Promise<void> {
  store.set<LintState>("lint", await runLintState(io));
}

export const lintSource: AgentSource<LintState> = {
  id: "lint",
  interested: isLintPath,
  async load(_io: AgentIO, prev?: LintState): Promise<LintState> {
    if (prev && (prev.result !== null || prev.error !== undefined)) return { ...prev, stale: true };
    return { result: null, ranAt: null, stale: false };
  },
};
