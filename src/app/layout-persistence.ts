// Workspace layout persistence: tabs, splits, modes, cursor and scroll, per vault, in the app-data KV
// (key `layout:<vaultId>`). Stored state is untrusted on load: parsing is defensive, versioned and never
// throws (T-01-61), and restoring only opens buffers and sets selections - it never writes (T-01-62).
import {
  MAX_SPLIT_DEPTH,
  MarkdownViewModel,
  WorkspaceTabs,
  type LayoutNode,
  type LeafSpec,
  type SplitDirection,
  type TreeSpec,
  type ViewMode,
  type Workspace,
} from "./Workspace";

export const LAYOUT_VERSION = 1;
export const MAX_LAYOUT_LEAVES = 200;
/** KV values are capped at 256 KiB by Rust; stay well under. */
const MAX_JSON_CHARS = 200_000;

export interface SerializedLeaf {
  id: string;
  path: string;
  mode: ViewMode;
  cursor?: { anchor: number; head: number };
  scroll?: number;
}
export type SerializedNode =
  | { type: "tabs"; activeIndex: number; leaves: SerializedLeaf[] }
  | { type: "split"; direction: SplitDirection; sizes: number[]; children: SerializedNode[] };
export interface SerializedLayout {
  version: 1;
  root: SerializedNode;
  activeLeafId: string | null;
}

/** KV keys are `^[a-z0-9][a-z0-9:_.-]{0,95}$`. */
export function layoutKey(vaultId: string): string {
  const id = vaultId.toLowerCase().replace(/[^a-z0-9_.-]/g, "_").slice(0, 80) || "default";
  return `layout:${id}`;
}

export function serializeLayout(ws: Workspace): SerializedLayout {
  let budget = MAX_LAYOUT_LEAVES;
  const leaf = (l: ReturnType<Workspace["getLeaves"]>[number]): SerializedLeaf | null => {
    const s = l.getViewState();
    if (s.path === null || budget <= 0) return null;
    budget--;
    const out: SerializedLeaf = { id: l.id, path: s.path, mode: s.mode ?? "live" };
    const v = l.view;
    if (v instanceof MarkdownViewModel) {
      const live = v.capture?.();
      const sel = live?.selection ?? v.lastSelection ?? v.pendingSelection;
      const scroll = live?.scroll ?? v.lastScroll ?? v.pendingScroll;
      if (sel) out.cursor = { anchor: sel.anchor, head: sel.head };
      if (scroll !== null && scroll !== undefined && Number.isFinite(scroll)) out.scroll = Math.round(scroll * 1000) / 1000;
    } else if (l.deferred) {
      if (l.deferred.selection) out.cursor = { ...l.deferred.selection };
      if (l.deferred.scroll !== undefined) out.scroll = l.deferred.scroll;
    }
    return out;
  };
  const node = (n: LayoutNode): SerializedNode => {
    if (n instanceof WorkspaceTabs) {
      const leaves: SerializedLeaf[] = [];
      let activeIndex = 0;
      n.children.forEach((l, i) => {
        const s = leaf(l);
        if (!s) return;
        if (i === n.activeIndex) activeIndex = leaves.length;
        leaves.push(s);
      });
      return { type: "tabs", activeIndex, leaves };
    }
    return { type: "split", direction: n.direction, sizes: [...n.sizes], children: n.children.map(node) };
  };
  return { version: LAYOUT_VERSION, root: node(ws.rootSplit), activeLeafId: ws.activeLeaf?.id ?? null };
}

export function serializeToJson(ws: Workspace): string {
  const json = JSON.stringify(serializeLayout(ws));
  if (json.length <= MAX_JSON_CHARS) return json;
  // Too big (pathological): keep structure, drop cursor/scroll.
  const l = serializeLayout(ws);
  const strip = (n: SerializedNode): void => {
    if (n.type === "tabs") n.leaves.forEach((x) => {
      delete x.cursor;
      delete x.scroll;
    });
    else n.children.forEach(strip);
  };
  strip(l.root);
  return JSON.stringify(l);
}

const isObj = (x: unknown): x is Record<string, unknown> => typeof x === "object" && x !== null && !Array.isArray(x);
const nonNegInt = (x: unknown): x is number => typeof x === "number" && Number.isInteger(x) && x >= 0 && x <= 1e9;

/** Validate stored JSON into a file-resolved tree; unknown/corrupt input yields null. */
export function parseLayout(ws: Workspace, json: string | null): { spec: TreeSpec; activeLeafId: string | null } | null {
  if (!json || json.length > 2_000_000) return null;
  let data: unknown;
  try {
    data = JSON.parse(json);
  } catch {
    return null;
  }
  if (!isObj(data) || data.version !== LAYOUT_VERSION || !isObj(data.root)) return null;
  let leafBudget = MAX_LAYOUT_LEAVES;

  const walk = (n: unknown, depth: number): TreeSpec | null => {
    if (!isObj(n)) return null;
    if (n.type === "tabs") {
      if (!Array.isArray(n.leaves)) return null;
      const leaves: LeafSpec[] = [];
      let activeIndex = 0;
      n.leaves.forEach((raw, i) => {
        if (!isObj(raw) || typeof raw.path !== "string" || leafBudget <= 0) return;
        const file = ws.vault.getFileByPath(raw.path);
        if (!file) return; // deleted since last run
        leafBudget--;
        const mode: ViewMode = raw.mode === "source" || raw.mode === "reading" ? raw.mode : "live";
        const leaf: LeafSpec = { file, mode };
        if (typeof raw.id === "string" && raw.id.length <= 64) leaf.id = raw.id;
        const c = raw.cursor;
        if (isObj(c) && nonNegInt(c.anchor) && nonNegInt(c.head)) leaf.selection = { anchor: c.anchor, head: c.head };
        if (typeof raw.scroll === "number" && Number.isFinite(raw.scroll)) leaf.scroll = Math.min(1, Math.max(0, raw.scroll));
        if (i === n.activeIndex) activeIndex = leaves.length;
        leaves.push(leaf);
      });
      return leaves.length ? { kind: "tabs", activeIndex, leaves } : null;
    }
    if (n.type === "split") {
      if (depth > MAX_SPLIT_DEPTH) return null;
      if (n.direction !== "vertical" && n.direction !== "horizontal") return null;
      if (!Array.isArray(n.children)) return null;
      const kids: unknown[] = n.children;
      const children: TreeSpec[] = [];
      const sizes: number[] = [];
      kids.forEach((c, i) => {
        const child = walk(c, depth + 1);
        if (!child) return;
        const sz = Array.isArray(n.sizes) ? n.sizes[i] : undefined;
        children.push(child);
        sizes.push(typeof sz === "number" && Number.isFinite(sz) && sz > 0 ? sz : 1 / kids.length);
      });
      if (children.length === 0) return null;
      if (children.length === 1) return children[0] as TreeSpec;
      const total = sizes.reduce((a, b) => a + b, 0);
      return { kind: "split", direction: n.direction, sizes: sizes.map((x) => x / total), children };
    }
    return null;
  };

  const spec = walk(data.root, 1);
  if (!spec) return null;
  return { spec, activeLeafId: typeof data.activeLeafId === "string" ? data.activeLeafId : null };
}

/** Install a stored layout. Never throws; returns whether anything was restored. */
export async function restoreLayout(ws: Workspace, json: string | null): Promise<boolean> {
  try {
    const parsed = parseLayout(ws, json);
    if (!parsed) {
      ws.setLayoutReady();
      return false;
    }
    await ws.installTree(parsed.spec, parsed.activeLeafId);
    return true;
  } catch {
    ws.setLayoutReady();
    return false;
  }
}

export interface LayoutPersistence {
  /** Write the current layout now (used before switching vaults and on shutdown). */
  flush(): Promise<void>;
  dispose(): void;
}

/** Debounced save of the layout on workspace changes. Attach AFTER restoreLayout. */
export function attachLayoutPersistence(
  ws: Workspace,
  vaultId: string,
  kv: { set(key: string, value: string): Promise<void> },
  delayMs = 500,
): LayoutPersistence {
  const key = layoutKey(vaultId);
  let timer: ReturnType<typeof setTimeout> | undefined;
  let last = "";
  const save = async (): Promise<void> => {
    clearTimeout(timer);
    timer = undefined;
    const json = serializeToJson(ws);
    if (json === last) return;
    last = json;
    try {
      await kv.set(key, json);
    } catch {
      last = ""; // retry on the next change
    }
  };
  const schedule = () => {
    clearTimeout(timer);
    timer = setTimeout(() => void save(), delayMs);
  };
  const refs = ["layout-change", "active-leaf-change", "editor-state-change"].map((n) => ws.on(n, schedule));
  return {
    flush: save,
    dispose() {
      clearTimeout(timer);
      refs.forEach((r) => ws.offref(r));
    },
  };
}
