// Pure derivations for the Backlinks panel (NAV-03). Reads the MetadataCache mirror only.
import type { LinkCache } from "../../editor/grammar/extract";
import { linkpathOf, type MetadataCache } from "../../model/MetadataCache";

export interface Backlink {
  sourcePath: string;
  count: number;
  links: LinkCache[];
}

export const CONTEXT_MAX = 200;

const basename = (p: string): string => p.slice(p.lastIndexOf("/") + 1).replace(/\.md$/i, "");

/** Notes linking to `activePath` (self-links excluded), sorted by basename then path. */
export function backlinksFor(cache: MetadataCache, activePath: string): Backlink[] {
  const out: Backlink[] = [];
  for (const [sourcePath, count] of Object.entries(cache.getBacklinksForPath(activePath))) {
    if (sourcePath === activePath) continue;
    const meta = cache.getCache(sourcePath);
    const links = meta
      ? [...meta.links, ...meta.embeds].filter(
          (l) => cache.getFirstLinkpathDest(linkpathOf(l.link), sourcePath)?.path === activePath,
        )
      : [];
    out.push({ sourcePath, count, links });
  }
  return out.sort((a, b) => {
    const x = basename(a.sourcePath).toLowerCase();
    const y = basename(b.sourcePath).toLowerCase();
    return x < y ? -1 : x > y ? 1 : a.sourcePath < b.sourcePath ? -1 : a.sourcePath > b.sourcePath ? 1 : 0;
  });
}

export interface LineContext {
  /** Zero-based line number. */
  line: number;
  text: string;
}

/** The (truncated) source line of each link, one entry per distinct line, in document order. */
export function lineContexts(text: string, links: LinkCache[]): LineContext[] {
  const lines = text.split(/\r\n|\r|\n/);
  const seen = new Set<number>();
  const out: LineContext[] = [];
  for (const l of [...links].sort((a, b) => a.position.start.offset - b.position.start.offset)) {
    const n = l.position.start.line;
    if (seen.has(n)) continue;
    seen.add(n);
    const raw = (lines[n] ?? "").trim();
    out.push({ line: n, text: raw.length > CONTEXT_MAX ? `${raw.slice(0, CONTEXT_MAX)}…` : raw });
  }
  return out;
}

export function displayName(path: string): string {
  return basename(path);
}
