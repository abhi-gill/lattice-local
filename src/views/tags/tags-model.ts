// NAV-08: pure tag hierarchy and filter derivations over the MetadataCache tag index.
export interface TagNode {
  /** Last path segment, e.g. `beta` for `#alpha/beta`. */
  name: string;
  /** Full tag with leading `#` in first-seen casing (used as the selection key, compared lowercase). */
  tag: string;
  /** Occurrences of exactly this tag. */
  self: number;
  /** self + all descendants. */
  total: number;
  children: TagNode[];
}

interface Building {
  name: string;
  tag: string;
  self: number;
  total: number;
  children: Map<string, Building>;
}

const cmp = (a: string, b: string): number => (a < b ? -1 : a > b ? 1 : 0);

/** Nested tag tree by `/`; case-insensitive merge, first-seen display casing; sorted by total desc then name. */
export function buildTagTree(tags: Record<string, number>): TagNode[] {
  const root = new Map<string, Building>();
  for (const [raw, count] of Object.entries(tags)) {
    const parts = (raw.startsWith("#") ? raw.slice(1) : raw).split("/").filter((p) => p.length > 0);
    if (parts.length === 0) continue;
    let level = root;
    let prefix = "#";
    let node: Building | undefined;
    const chain: Building[] = [];
    for (const part of parts) {
      prefix = prefix === "#" ? `#${part}` : `${prefix}/${part}`;
      const key = part.toLowerCase();
      node = level.get(key);
      if (!node) {
        node = { name: part, tag: prefix, self: 0, total: 0, children: new Map() };
        level.set(key, node);
      }
      chain.push(node);
      level = node.children;
    }
    node!.self += count;
    for (const n of chain) n.total += count;
  }
  const finish = (m: Map<string, Building>): TagNode[] =>
    [...m.values()]
      .map((b) => ({ name: b.name, tag: b.tag, self: b.self, total: b.total, children: finish(b.children) }))
      .sort((a, b) => b.total - a.total || cmp(a.name.toLowerCase(), b.name.toLowerCase()));
  return finish(root);
}

export interface TagSource {
  getTags(): Record<string, number>;
  getFilesWithTag(tag: string): string[];
}

const norm = (t: string): string => (t.startsWith("#") ? t : `#${t}`).toLowerCase();

/** Notes carrying a tag or any descendant tag (`#a` includes `#a/b`). Sorted by path. */
export function filesForTag(src: TagSource, tag: string): string[] {
  const base = norm(tag);
  const out = new Set<string>();
  for (const t of Object.keys(src.getTags())) {
    const k = t.toLowerCase();
    if (k === base || k.startsWith(`${base}/`)) for (const p of src.getFilesWithTag(t)) out.add(p);
  }
  return [...out].sort(cmp);
}

/** Notes having ALL selected tags (AND), each matched with descendants. Empty selection -> empty. */
export function filesForTags(src: TagSource, selected: readonly string[]): string[] {
  let result = null as Set<string> | null;
  for (const tag of selected) {
    const files = new Set(filesForTag(src, tag));
    result = result === null ? files : new Set([...result].filter((p) => files.has(p)));
  }
  return result ? [...result].sort(cmp) : [];
}
