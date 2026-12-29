// Compat hit log (Pattern 3, PLGN-05 success criterion 1 / success criterion 4).
//
// Every time a plugin touches an obsidian member Lattice does not implement, the obsidian Proxy
// records a hit here. Hits drive the honest per-plugin compatibility report and make partial
// support VISIBLE instead of silent (Pitfall 3). The user is notified at most once per member per
// session (so a plugin spamming an unsupported call does not spam the UI), and the aggregate is
// persisted through the existing app-data KV in src/ipc — no new broker command (D-04).
import { setAppState } from "../../ipc/state";

/** app-data KV key the aggregated compat hits are persisted under (UI state, never secrets). */
export const HIT_LOG_STORAGE_KEY = "plugin-compat:hits";

/** One recorded use of an unsupported/unknown obsidian member. */
export interface CompatHit {
  /** The plugin whose code touched the member. */
  pluginId: string;
  /** The obsidian member name (or module specifier) touched. */
  member: string;
  /**
   * `unsupported` = documented in the pinned d.ts but not implemented;
   * `unknown` = not in the d.ts;
   * `extension` = an UNDOCUMENTED member Lattice deliberately implements as a sanctioned compat
   *   extension (05-RESEARCH Pattern 3) — recorded for the honest report, but NOT a problem, so it
   *   never raises a user Notice.
   */
  kind: "unsupported" | "unknown" | "extension";
  /** Top stack frame at the point of use, for the report (best-effort). */
  stackTop: string;
  /** Epoch ms when recorded. */
  ts: number;
}

/** User-facing notifier (wired to a real Notice by a later UI plan). */
export type Notifier = (message: string) => void;

function captureStackTop(): string {
  const stack = new Error().stack;
  if (!stack) return "";
  // Skip the Error line + this frame + record() frame; return the first caller frame.
  const lines = stack.split("\n").slice(3);
  return (lines[0] ?? "").trim();
}

/**
 * In-memory hit recorder with per-member Notice dedupe and best-effort persistence.
 *
 * A single shared instance (`compatHitLog`) backs the live obsidian module; tests construct their
 * own instance and inject a spy notifier.
 */
export class HitLog {
  private readonly recorded: CompatHit[] = [];
  private readonly notified = new Set<string>();
  private notifier: Notifier = () => {};

  /** Install the user-facing notifier (idempotent; last one wins). */
  setNotifier(notifier: Notifier): void {
    this.notifier = notifier;
  }

  /** Record one use. Dedupes the Notice per member; persists the aggregate best-effort. */
  record(input: { pluginId: string; member: string; kind: CompatHit["kind"]; stackTop?: string }): void {
    const hit: CompatHit = {
      pluginId: input.pluginId,
      member: input.member,
      kind: input.kind,
      stackTop: input.stackTop ?? captureStackTop(),
      ts: Date.now(),
    };
    this.recorded.push(hit);

    // A sanctioned compat extension is implemented ON PURPOSE (not a gap), so it is recorded for the
    // report but never surfaced as a user Notice — only `unsupported`/`unknown` reaches the user.
    if (input.kind !== "extension") {
      const noticeKey = `${input.pluginId}\u0000${input.member}`;
      if (!this.notified.has(noticeKey)) {
        this.notified.add(noticeKey);
        const detail =
          input.kind === "unsupported"
            ? `uses unsupported API obsidian.${input.member}`
            : `probed unknown API obsidian.${input.member}`;
        this.notifier(`Lattice: plugin "${input.pluginId}" ${detail}.`);
      }
    }

    this.persist();
  }

  /** All recorded hits this session (newest last). */
  hits(): readonly CompatHit[] {
    return this.recorded;
  }

  /** Persist an aggregate count map through the app-data KV. Best-effort: telemetry never throws. */
  private persist(): void {
    const counts: Record<string, number> = {};
    for (const hit of this.recorded) {
      const key = `${hit.pluginId}\u0000${hit.kind}\u0000${hit.member}`;
      counts[key] = (counts[key] ?? 0) + 1;
    }
    void setAppState(HIT_LOG_STORAGE_KEY, JSON.stringify(counts)).catch(() => {
      // A missing/offline KV must not break plugin execution; the report degrades, not the plugin.
    });
  }
}

/** The process-wide compat hit log backing the live obsidian module. */
export const compatHitLog = new HitLog();
