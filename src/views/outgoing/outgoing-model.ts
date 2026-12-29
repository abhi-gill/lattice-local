// Pure derivation for the Outgoing links panel (NAV-04).
import type { TFile } from "../../model/TFile";
import { linkpathOf, type MetadataCache } from "../../model/MetadataCache";

export interface OutgoingLink {
  linktext: string;
  displayText: string;
  /** Resolved destination path, or null when the link is unresolved. */
  destPath: string | null;
  count: number;
}

/** Links (and embeds) of `file` merged by target, in order of first appearance. Same-note `#heading` links are omitted. */
export function outgoingFor(cache: MetadataCache, file: TFile): OutgoingLink[] {
  const meta = cache.getFileCache(file);
  if (!meta) return [];
  const merged = new Map<string, OutgoingLink>();
  const all = [...meta.links, ...meta.embeds].sort((a, b) => a.position.start.offset - b.position.start.offset);
  for (const l of all) {
    const linktext = linkpathOf(l.link);
    if (linktext === "") continue;
    const dest = cache.getFirstLinkpathDest(linktext, file.path)?.path ?? null;
    const key = dest ?? `?${linktext.toLowerCase()}`;
    const cur = merged.get(key);
    if (cur) cur.count++;
    else merged.set(key, { linktext, displayText: l.displayText || linktext, destPath: dest, count: 1 });
  }
  return [...merged.values()];
}
