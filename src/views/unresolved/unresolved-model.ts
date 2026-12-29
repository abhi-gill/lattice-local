// Pure aggregation for the vault-wide Unresolved links panel (NAV-04).
export interface UnresolvedSource {
  path: string;
  count: number;
}

export interface UnresolvedRow {
  linktext: string;
  total: number;
  sources: UnresolvedSource[];
}

/** Group `unresolvedLinks` by link text (case-insensitive); sorted by total desc, then text. */
export function unresolvedAggregate(unresolvedLinks: Record<string, Record<string, number>>): UnresolvedRow[] {
  const groups = new Map<string, { linktext: string; total: number; sources: Map<string, number> }>();
  for (const src of Object.keys(unresolvedLinks).sort()) {
    for (const [linktext, n] of Object.entries(unresolvedLinks[src] ?? {})) {
      if (linktext === "" || n <= 0) continue;
      const key = linktext.toLowerCase();
      let g = groups.get(key);
      if (!g) groups.set(key, (g = { linktext, total: 0, sources: new Map() }));
      g.total += n;
      g.sources.set(src, (g.sources.get(src) ?? 0) + n);
    }
  }
  return [...groups.values()]
    .map((g) => ({
      linktext: g.linktext,
      total: g.total,
      sources: [...g.sources].map(([path, count]) => ({ path, count })),
    }))
    .sort((a, b) => b.total - a.total || (a.linktext.toLowerCase() < b.linktext.toLowerCase() ? -1 : a.linktext.toLowerCase() > b.linktext.toLowerCase() ? 1 : 0));
}
