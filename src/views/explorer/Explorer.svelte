<script lang="ts">
  // Virtualized file explorer (NAV-01). Model objects stay plain; a version counter re-derives rows.
  import { onDestroy, onMount, tick } from "svelte";
  import type { Services } from "../../app/services";
  import { useVersion } from "../../model/bridge.svelte";
  import { TFile } from "../../model/TFile";
  import { TFolder, type TAbstractFile } from "../../model/TFolder";
  import ConfirmDialog from "./ConfirmDialog.svelte";
  import ContextMenu from "./ContextMenu.svelte";
  import FileIcon from "./icons/FileIcon.svelte";
  import FolderIcon from "./icons/FolderIcon.svelte";
  import {
    countDescendants,
    flatten,
    joinPath,
    keyAction,
    uniqueName,
    validateName,
    visibleWindow,
    type MenuItem,
    type StateKV,
    type Row,
  } from "./tree-model";

  let { services, vaultId, state: kv }: { services: Services; vaultId: string; state: StateKV } = $props();

  const ROW_HEIGHT = 24;
  const PERSIST_DEBOUNCE_MS = 300;

  // svelte-ignore state_referenced_locally
  const { vault, workspace } = services;
  const treeVersion = useVersion(vault, ["create", "delete", "rename"]);
  const activeVersion = useVersion(workspace, ["active-leaf-change", "file-open"]);

  // Replaced immutably on every change, so a plain Set is fine (no in-place mutation to track).
  let expanded = $state<Set<string>>(new Set());
  let scrollTop = $state(0);
  let viewportHeight = $state(0);
  let focusIndex = $state(0);
  let menu = $state<{ x: number; y: number; target: TAbstractFile | null } | null>(null);
  let confirm = $state<TAbstractFile | null>(null);
  let editing = $state<{ folder: TFolder; value: string; error: string | null } | null>(null);
  let errorMessage = $state<string | null>(null);

  let scroller: HTMLDivElement;
  let persistTimer: ReturnType<typeof setTimeout> | null = null;
  let loaded = false;

  const storageKey = $derived(`explorer:expanded:${vaultId}`);

  const rows = $derived.by<Row[]>(() => {
    void treeVersion.current;
    return flatten(vault.getRoot(), expanded);
  });

  type Item = { type: "row"; row: Row; index: number } | { type: "edit"; depth: number };

  /** Rows plus the inline "new folder" entry directly under its parent. */
  const items = $derived.by<Item[]>(() => {
    const out: Item[] = rows.map((row, index) => ({ type: "row", row, index }));
    if (editing) {
      const f = editing.folder;
      if (f.path === "/") out.unshift({ type: "edit", depth: 0 });
      else {
        const at = rows.findIndex((r) => r.node === f);
        out.splice(at + 1, 0, { type: "edit", depth: (rows[at]?.depth ?? 0) + 1 });
      }
    }
    return out;
  });

  const win = $derived(visibleWindow(items, scrollTop, viewportHeight || 600, ROW_HEIGHT, 8));
  const slice = $derived(items.slice(win.start, win.end));

  const activePath = $derived.by(() => {
    void activeVersion.current;
    return workspace.getActiveFile()?.path ?? null;
  });

  function persistNow() {
    if (persistTimer) clearTimeout(persistTimer);
    persistTimer = null;
    void kv.set(storageKey, JSON.stringify([...expanded].sort())).catch(() => undefined);
  }

  function schedulePersist() {
    if (!loaded) return;
    if (persistTimer) clearTimeout(persistTimer);
    persistTimer = setTimeout(persistNow, PERSIST_DEBOUNCE_MS);
  }

  function setExpanded(path: string, open: boolean) {
    // eslint-disable-next-line svelte/prefer-svelte-reactivity
    const next = new Set(expanded);
    if (open) next.add(path);
    else next.delete(path);
    expanded = next;
    schedulePersist();
  }

  onMount(() => {
    const measure = () => {
      viewportHeight = scroller.clientHeight;
    };
    measure();
    let ro: ResizeObserver | undefined;
    if (typeof ResizeObserver !== "undefined") {
      ro = new ResizeObserver(measure);
      ro.observe(scroller);
    }
    void (async () => {
      try {
        const raw = await kv.get(storageKey);
        const parsed: unknown = raw ? JSON.parse(raw) : [];
        if (Array.isArray(parsed)) {
          // eslint-disable-next-line svelte/prefer-svelte-reactivity
          const merged = new Set(expanded);
          for (const p of parsed) if (typeof p === "string") merged.add(p);
          expanded = merged;
        }
      } catch {
        // Corrupt or unavailable state: start collapsed.
      }
      loaded = true;
    })();
    return () => ro?.disconnect();
  });

  onDestroy(() => {
    if (persistTimer) persistNow();
    treeVersion.dispose();
    activeVersion.dispose();
  });

  // ---- actions ---------------------------------------------------------

  function parentFolderOf(node: TAbstractFile | null): TFolder {
    if (!node) return vault.getRoot();
    return node instanceof TFolder ? node : (node.parent ?? vault.getRoot());
  }

  /** Click opens in the current tab; Cmd/Ctrl-click (or middle-click) opens a new tab. */
  async function activate(row: Row, newTab = false) {
    if (row.kind === "folder") setExpanded(row.node.path, !row.expanded);
    else await workspace.openFile(row.node as TFile, { newLeaf: newTab });
  }

  async function newNote(folder: TFolder) {
    errorMessage = null;
    try {
      const file = await vault.create(joinPath(folder, uniqueName(folder)), "");
      if (folder.path !== "/") setExpanded(folder.path, true);
      await workspace.openFile(file);
    } catch (e) {
      errorMessage = String(e);
    }
  }

  function startNewFolder(folder: TFolder) {
    errorMessage = null;
    if (folder.path !== "/") setExpanded(folder.path, true);
    editing = { folder, value: "", error: null };
  }

  async function commitNewFolder() {
    if (!editing) return;
    const name = editing.value.trim();
    const bad = validateName(name);
    if (bad) {
      editing.error = bad;
      return;
    }
    const path = joinPath(editing.folder, name);
    if (vault.getAbstractFileByPath(path)) {
      editing.error = "A file or folder with that name already exists";
      return;
    }
    try {
      await vault.createFolder(path);
      editing = null;
      setExpanded(path, true);
    } catch (e) {
      if (editing) editing.error = String(e);
    }
  }

  async function doDelete(node: TAbstractFile) {
    confirm = null;
    errorMessage = null;
    try {
      const prefix = node.path + "/";
      for (const leaf of [...workspace.getLeaves()]) {
        const p = leaf.file?.path;
        if (p && (p === node.path || p.startsWith(prefix))) await workspace.closeLeaf(leaf);
      }
      await vault.trash(node);
    } catch (e) {
      errorMessage = String(e);
    }
  }

  function menuItems(target: TAbstractFile | null): MenuItem[] {
    const folder = parentFolderOf(target);
    const list: MenuItem[] = [
      { label: "New note", onselect: () => void newNote(folder) },
      { label: "New folder", onselect: () => startNewFolder(folder) },
    ];
    if (target instanceof TFile) {
      const path = target.path;
      const marked = services.bookmarks.isBookmarked(path);
      list.push({
        label: marked ? "Remove bookmark" : "Add to bookmarks",
        onselect: () => void services.bookmarks.ensureLoaded().then(() => services.bookmarks.toggle(path)),
      });
    }
    if (target) list.push({ label: "Delete", danger: true, onselect: () => (confirm = target) });
    return list;
  }

  function confirmMessage(node: TAbstractFile): string {
    if (node instanceof TFolder) {
      const n = countDescendants(node);
      return `Move '${node.name}' and its ${n} ${n === 1 ? "item" : "items"} to trash?`;
    }
    return `Move '${node.name}' to trash?`;
  }

  // ---- keyboard ----------------------------------------------------------

  async function focusRow(index: number) {
    focusIndex = index;
    const top = index * ROW_HEIGHT;
    const h = scroller.clientHeight || viewportHeight || 600;
    if (top < scroller.scrollTop) scroller.scrollTop = top;
    else if (top + ROW_HEIGHT > scroller.scrollTop + h) scroller.scrollTop = top + ROW_HEIGHT - h;
    scrollTop = scroller.scrollTop;
    await tick();
    scroller.querySelector<HTMLElement>(`[data-row-index="${index}"]`)?.focus();
  }

  async function onkeydown(e: KeyboardEvent) {
    if (editing || e.metaKey || e.ctrlKey || e.altKey) return;
    const act = keyAction(rows, focusIndex, e.key);
    if (act.type === "none") return;
    e.preventDefault();
    if (act.type === "focus") await focusRow(act.index);
    else if (act.type === "expand") setExpanded(act.path, true);
    else if (act.type === "collapse") setExpanded(act.path, false);
    else await workspace.openFile(act.file);
  }

  function openMenu(e: MouseEvent, target: TAbstractFile | null) {
    e.preventDefault();
    e.stopPropagation();
    menu = { x: e.clientX, y: e.clientY, target };
  }

  function autofocus(node: HTMLInputElement) {
    node.focus();
  }
</script>

<div class="lattice-explorer" data-testid="explorer">
  {#if errorMessage}
    <div class="lattice-explorer-error" role="alert">{errorMessage}</div>
  {/if}
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div
    class="lattice-explorer-scroll"
    bind:this={scroller}
    onscroll={() => (scrollTop = scroller.scrollTop)}
    oncontextmenu={(e) => openMenu(e, null)}
    {onkeydown}
  >
    <div role="tree" aria-label="Files" style:height="{win.totalHeight + (editing ? ROW_HEIGHT : 0)}px" style:position="relative">
      <div style:position="absolute" style:top="{win.offsetTop}px" style:left="0" style:right="0">
        {#each slice as item (item.type === "row" ? item.row.node.path : "__edit__")}
          {#if item.type === "row"}
            {@const row = item.row}
            <div
              role="treeitem"
              aria-level={row.depth + 1}
              aria-expanded={row.kind === "folder" ? row.expanded : undefined}
              aria-selected={row.node.path === activePath}
              class="lattice-row"
              class:active={row.node.path === activePath}
              tabindex={item.index === focusIndex ? 0 : -1}
              data-row-index={item.index}
              data-path={row.node.path}
              style:height="{ROW_HEIGHT}px"
              style:padding-left="{8 + row.depth * 14}px"
              onclick={(e) => {
                focusIndex = item.index;
                void activate(row, e.metaKey || e.ctrlKey);
              }}
              onauxclick={(e) => {
                if (e.button !== 1) return;
                e.preventDefault();
                void activate(row, true);
              }}
              onfocus={() => (focusIndex = item.index)}
              oncontextmenu={(e) => openMenu(e, row.node)}
              onkeydown={() => {}}
            >
              {#if row.kind === "folder"}
                <FolderIcon open={row.expanded} />
              {:else}
                <FileIcon ext={(row.node as TFile).extension} />
              {/if}
              <span class="name">{row.node.name}</span>
            </div>
          {:else}
            <div class="lattice-row editing" style:height="{ROW_HEIGHT}px" style:padding-left="{8 + item.depth * 14}px">
              <FolderIcon />
              <input
                type="text"
                aria-label="New folder name"
                placeholder="Folder name"
                use:autofocus
                bind:value={editing!.value}
                onkeydown={(e) => {
                  e.stopPropagation();
                  if (e.key === "Enter") {
                    e.preventDefault();
                    void commitNewFolder();
                  } else if (e.key === "Escape") {
                    e.preventDefault();
                    editing = null;
                  }
                }}
                onblur={() => (editing = null)}
              />
              {#if editing?.error}<span class="err" role="alert">{editing.error}</span>{/if}
            </div>
          {/if}
        {/each}
      </div>
    </div>
  </div>

  {#if menu}
    <ContextMenu x={menu.x} y={menu.y} items={menuItems(menu.target)} onclose={() => (menu = null)} />
  {/if}
  {#if confirm}
    {@const target = confirm}
    <ConfirmDialog
      message={confirmMessage(target)}
      confirmLabel="Move to trash"
      onconfirm={() => void doDelete(target)}
      oncancel={() => (confirm = null)}
    />
  {/if}
</div>
