// Link navigation at the workspace level: resolve through the MetadataCache, scroll to #Heading / #^block,
// create unresolved targets on click, and route external urls to Rust. Plus the follow-link commands.
import { EditorView } from "@codemirror/view";
import { linkAt, followHit, type LinkActions } from "../editor/links/follow";
import { extractMetadata } from "../editor/grammar/extract";
import { openExternal } from "../ipc/external";
import { isValidVaultPath } from "../model/Vault";
import type { TFile } from "../model/TFile";
import type { Services } from "./services";
import { MarkdownViewModel } from "./Workspace";

type LinkServices = Pick<Services, "vault" | "workspace" | "metadataCache" | "bufferStore">;

/** Heading/block comparison: case-insensitive, whitespace-collapsed, ignoring chars Obsidian strips from links. */
function norm(s: string): string {
  return s
    .replace(/[#|^:%[\]\\]/g, " ")
    .replace(/\s+/g, " ")
    .trim()
    .toLowerCase();
}

/** Zero-based line of `#Heading` / `#^block` inside `text`, or null. Nested `#A#B` targets the last segment. */
export function findSubpathLine(text: string, subpath: string): number | null {
  const sp = subpath.startsWith("#") ? subpath.slice(1) : subpath;
  if (sp === "") return null;
  const meta = extractMetadata(text);
  if (sp.startsWith("^")) {
    const id = sp.slice(1).toLowerCase();
    const b = meta.blocks.find((x) => x.id.toLowerCase() === id);
    return b ? b.position.start.line : null;
  }
  const segs = sp.split("#").filter((x) => x.trim() !== "");
  const want = norm(segs[segs.length - 1] ?? "");
  if (want === "") return null;
  const h = meta.headings.find((x) => norm(x.heading) === want);
  return h ? h.position.start.line : null;
}

/** Split `Note#Heading` into the linkpath and its `#subpath` (alias is already removed by callers). */
export function splitLinktext(linktext: string): { linkpath: string; subpath: string } {
  const noAlias = linktext.split("|")[0] ?? "";
  const i = noAlias.indexOf("#");
  return i < 0 ? { linkpath: noAlias.trim(), subpath: "" } : { linkpath: noAlias.slice(0, i).trim(), subpath: noAlias.slice(i) };
}

/**
 * Where a new note for an unresolved link goes: `<linkpath>.md` in the vault root, or under the source
 * note's folder when the `folder/note` path form was used. Null for anything that could escape the vault.
 */
export function newNotePath(linkpath: string, sourcePath: string): string | null {
  const lp = linkpath.trim();
  if (lp === "" || lp.includes("\\") || lp.startsWith("/") || /[\u0000-\u001f\u007f]/.test(lp)) return null;
  const withExt = lp.toLowerCase().endsWith(".md") ? lp : `${lp}.md`;
  let path = withExt;
  if (withExt.includes("/")) {
    const i = sourcePath.lastIndexOf("/");
    if (i >= 0) path = `${sourcePath.slice(0, i)}/${withExt}`;
  }
  if (!isValidVaultPath(path)) return null;
  if (path.split("/").some((seg) => seg.trim() === "" || seg.startsWith("."))) return null;
  return path;
}

async function ensureFolders(vault: LinkServices["vault"], path: string): Promise<void> {
  const parts = path.split("/");
  parts.pop();
  let acc = "";
  for (const p of parts) {
    acc = acc ? `${acc}/${p}` : p;
    if (!vault.getFolderByPath(acc)) await vault.createFolder(acc);
  }
}

/**
 * Create the note an unresolved link points at (empty, never overwriting; folders created as needed).
 * Returns null when the name is unsafe, the target already exists, or the vault refuses.
 */
export async function createNoteForLink(
  s: Pick<LinkServices, "vault">,
  linktext: string,
  sourcePath: string,
): Promise<TFile | null> {
  const path = newNotePath(splitLinktext(linktext).linkpath, sourcePath);
  if (!path || s.vault.getFileByPath(path)) return null;
  try {
    await ensureFolders(s.vault, path);
    return await s.vault.create(path, "");
  } catch {
    return null; // target appeared meanwhile (noclobber) or the vault refused it
  }
}

export function createLinkActions(s: LinkServices, external: (url: string) => Promise<void> = openExternal): LinkActions {
  async function openLink(linktext: string, sourcePath: string, newLeaf: boolean): Promise<void> {
    const { linkpath, subpath } = splitLinktext(linktext);
    let file: TFile | null =
      linkpath === "" ? s.vault.getFileByPath(sourcePath) : s.metadataCache.getFirstLinkpathDest(linkpath, sourcePath);
    if (!file) {
      if (linkpath === "") return;
      s.workspace.trigger("link-unresolved", linktext, sourcePath);
      file = await createNoteForLink(s, linkpath, sourcePath);
      if (!file) return;
    }
    if (file.extension !== "md") {
      await s.workspace.openFile(file, { newLeaf });
      return;
    }
    let line: number | undefined;
    if (subpath) {
      const entry = await s.bufferStore.get(file);
      const text = (entry.view?.state ?? entry.state).doc.toString();
      line = findSubpathLine(text, subpath) ?? undefined;
    }
    const leaf = await s.workspace.openFile(file, { newLeaf, ...(line !== undefined ? { line, col: 0 } : {}) });
    const view = leaf.view;
    if (line !== undefined && view instanceof MarkdownViewModel && view.entry.view) {
      // Already-mounted editors never run the mount-time cursor handoff, so move now.
      const v = view.entry.view;
      const l = v.state.doc.line(Math.min(line, v.state.doc.lines - 1) + 1);
      v.dispatch({ selection: { anchor: l.from }, effects: EditorView.scrollIntoView(l.from, { y: "start" }) });
      view.pendingCursor = null;
    }
  }
  return { openLink, openExternal: (url) => external(url) };
}

function activeEditor(s: Services): { view: EditorView; source: string } | null {
  const v = s.workspace.activeLeaf?.view;
  if (!(v instanceof MarkdownViewModel) || !v.entry.view) return null;
  return { view: v.entry.view, source: v.file.path };
}

export function registerLinkCommands(s: Services): void {
  const run = (newLeaf: boolean) => (checking: boolean) => {
    const ed = activeEditor(s);
    if (!ed) return false;
    const hit = linkAt(ed.view.state, ed.view.state.selection.main.head);
    if (!hit) return false;
    if (!checking) followHit(ed.view, hit, newLeaf);
    return true;
  };
  s.commands.addCommand({
    id: "editor:follow-link",
    name: "Follow link under cursor",
    hotkeys: [{ modifiers: ["Mod"], key: "Enter" }],
    checkCallback: run(false),
  });
  s.commands.addCommand({
    id: "editor:open-link-in-new-tab",
    name: "Open link under cursor in new tab",
    checkCallback: run(true),
  });
}
