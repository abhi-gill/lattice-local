// Test-only mock of `search_vault` / `search_cancel`: AND-of-terms substring (or regex) search over the
// in-memory vault, streamed through the mocked Channel in small async batches so cancellation can interleave.
import type { SearchEvent, SearchFileResult } from "../../ipc/types";
import { endChannel, registerMockCommand, sendChannelMessage } from "../mock-ipc";
import { memoryVault } from "./vault-basic";

let nextId = 0;
let current: { id: number; cancelled: boolean } | null = null;

const BATCH = 25;
const tick = (): Promise<void> => new Promise((r) => setTimeout(r, 0));

function parse(query: string): { pos: string[]; neg: string[] } {
  const pos: string[] = [];
  const neg: string[] = [];
  for (const m of query.matchAll(/(-?)"([^"]*)"|(\S+)/g)) {
    const word = m[3] ?? m[2] ?? "";
    if (!word) continue;
    if (m[3] !== undefined && m[3].startsWith("-") && m[3].length > 1) neg.push(m[3].slice(1));
    else pos.push(word);
  }
  return { pos, neg };
}

registerMockCommand("search_vault", (a) => {
  const query = String(a.query ?? "");
  const opts = (a.options ?? {}) as { matchCase?: boolean; regex?: boolean; limitMatches?: number };
  const limit = Math.min(Math.max(opts.limitMatches ?? 5000, 1), 5000);
  const { pos, neg } = parse(query);
  const channel = a.onEvent;
  if (current) current.cancelled = true;
  const run = { id: ++nextId, cancelled: false };
  current = run;
  const send = (e: SearchEvent): void => sendChannelMessage(channel, e);
  const flags = opts.matchCase ? "" : "i";
  const toRe = (t: string): RegExp => {
    try {
      return new RegExp(opts.regex ? t : t.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"), flags);
    } catch {
      throw "invalid argument: invalid regular expression";
    }
  };
  const pres = pos.map(toRe);
  const nres = neg.map(toRe);
  void (async () => {
    let files = 0;
    let matches = 0;
    let truncated = false;
    let batch: SearchFileResult[] = [];
    const paths = pres.length
      ? memoryVault.paths().filter((p) => p.toLowerCase().endsWith(".md") && !p.split("/").some((c) => c.startsWith("."))).sort()
      : [];
    for (let i = 0; i < paths.length && !run.cancelled; i++) {
      if (i % BATCH === 0) await tick();
      if (run.cancelled) break;
      const text = memoryVault.text(paths[i]);
      if (!pres.every((r) => r.test(text)) || nres.some((r) => r.test(text))) continue;
      const found: SearchFileResult["matches"] = [];
      text.split("\n").forEach((line, n) => {
        const hit = pres.map((r) => r.exec(line)).find((m) => m);
        if (hit && found.length < 50) found.push({ line: n + 1, col: hit.index, len: hit[0].length, preview: line.slice(0, 200) });
      });
      if (!found.length) continue;
      const room = limit - matches;
      if (found.length > room) {
        found.length = room;
        truncated = true;
      }
      matches += found.length;
      files += 1;
      batch.push({ path: paths[i], matches: found });
      if (batch.length >= BATCH) {
        send({ kind: "batch", id: run.id, results: batch });
        batch = [];
      }
      if (truncated || matches >= limit) {
        truncated = true;
        break;
      }
    }
    if (batch.length && !run.cancelled) send({ kind: "batch", id: run.id, results: batch });
    send({ kind: "done", id: run.id, truncated, cancelled: run.cancelled, files, matches });
    endChannel(channel);
    if (current === run) current = null;
  })();
  return run.id;
});

registerMockCommand("search_cancel", (a) => {
  if (current && current.id === Number(a.id)) current.cancelled = true;
});
