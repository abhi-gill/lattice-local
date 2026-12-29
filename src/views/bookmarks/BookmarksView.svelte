<script lang="ts">
  // NAV-11: bookmarks panel. Titles and paths are untrusted text: rendered only as text nodes.
  import { onDestroy, onMount, tick } from "svelte";
  import { SvelteSet } from "svelte/reactivity";
  import type { BookmarkNode } from "../../model/Bookmarks";
  import type { SidebarPanelProps } from "../sidebar/registry";

  let { services }: SidebarPanelProps = $props();
  // svelte-ignore state_referenced_locally
  const { bookmarks, vault, workspace } = services;

  interface Row {
    id: string;
    type: "file" | "group";
    label: string;
    path?: string;
    missing: boolean;
    items: Row[];
  }

  const baseName = (p: string) => p.slice(p.lastIndexOf("/") + 1).replace(/\.md$/i, "");

  let rev = $state(0);
  const bump = () => rev++;
  const refs = [bookmarks.on("changed", bump)];
  const vaultRefs = (["create", "delete", "rename"] as const).map((n) => vault.on(n, bump));
  onDestroy(() => {
    for (const r of refs) bookmarks.offref(r);
    for (const r of vaultRefs) vault.offref(r);
  });
  onMount(() => {
    void bookmarks.ensureLoaded().then(bump);
  });

  function toRow(n: BookmarkNode): Row {
    return n.type === "group"
      ? { id: n.id, type: "group", label: n.title || "Untitled group", missing: false, items: (n.items ?? []).map(toRow) }
      : {
          id: n.id,
          type: "file",
          label: n.title || baseName(n.path ?? ""),
          path: n.path,
          missing: !vault.getFileByPath(n.path ?? ""),
          items: [],
        };
  }

  const rows = $derived.by(() => {
    void rev;
    return bookmarks.list().map(toRow);
  });
  const groups = $derived.by(() => {
    const out: { id: string; label: string }[] = [];
    const walk = (list: Row[]) => {
      for (const r of list) {
        if (r.type !== "group") continue;
        out.push({ id: r.id, label: r.label });
        walk(r.items);
      }
    };
    walk(rows);
    return out;
  });

  const collapsed = new SvelteSet<string>();
  let editing = $state<string | null>(null);
  let draft = $state("");
  let moving = $state<string | null>(null);

  async function open(r: Row, e: MouseEvent | KeyboardEvent) {
    if (r.missing || !r.path) return;
    const file = vault.getFileByPath(r.path);
    if (!file) return;
    await workspace.openFile(file, { newLeaf: e.metaKey || e.ctrlKey });
  }

  function toggleGroup(id: string) {
    if (!collapsed.delete(id)) collapsed.add(id);
  }

  async function startRename(r: Row) {
    editing = r.id;
    draft = r.label;
    await tick();
    const el = document.querySelector<HTMLInputElement>('[data-testid="bookmark-rename"]');
    el?.focus();
    el?.select();
  }

  function commitRename() {
    if (editing === null) return;
    const id = editing;
    editing = null;
    if (draft.trim() !== "" || bookmarks.findById(id)?.type === "file") bookmarks.renameItem(id, draft);
  }

  async function newGroup() {
    const g = bookmarks.addGroup("New group");
    if (g) await startRename({ id: g.id, type: "group", label: "New group", missing: false, items: [] });
  }

  function moveTo(id: string, group: string | null) {
    moving = null;
    bookmarks.moveItem(id, group);
  }
</script>

{#snippet item(r: Row, depth: number)}
  <li class="lattice-bookmark" class:missing={r.missing} data-testid="bookmark-item" data-type={r.type} data-path={r.path ?? ""} style:padding-left="{depth * 14 + 6}px">
    <div class="lattice-bookmark-row">
      {#if editing === r.id}
        <input
          class="lattice-bookmark-rename"
          data-testid="bookmark-rename"
          aria-label="Bookmark title"
          bind:value={draft}
          onblur={commitRename}
          onkeydown={(e) => {
            if (e.key === "Enter") commitRename();
            else if (e.key === "Escape") editing = null;
          }}
        />
      {:else if r.type === "group"}
        <button type="button" class="lattice-bookmark-title" data-testid="bookmark-group" aria-expanded={!collapsed.has(r.id)} onclick={() => toggleGroup(r.id)}>
          <span aria-hidden="true">{collapsed.has(r.id) ? "▸" : "▾"}</span>
          {r.label}
        </button>
      {:else}
        <button
          type="button"
          class="lattice-bookmark-title"
          data-testid="bookmark-open"
          title={r.missing ? "missing" : (r.path ?? "")}
          aria-disabled={r.missing}
          onclick={(e) => void open(r, e)}>{r.label}</button
        >
        {#if r.missing}<span class="lattice-bookmark-badge">missing</span>{/if}
      {/if}
      <span class="lattice-bookmark-actions">
        <button type="button" aria-label="Rename bookmark" data-testid="bookmark-rename-btn" onclick={() => void startRename(r)}>Rename</button>
        <button type="button" aria-label="Move bookmark" data-testid="bookmark-move" onclick={() => (moving = moving === r.id ? null : r.id)}>Move</button>
        <button type="button" aria-label="Remove bookmark" data-testid="bookmark-remove" onclick={() => bookmarks.removeItem(r.id)}>Remove</button>
      </span>
    </div>
    {#if moving === r.id}
      <div class="lattice-bookmark-menu" role="menu" data-testid="bookmark-move-menu">
        <button type="button" role="menuitem" onclick={() => moveTo(r.id, null)}>Top level</button>
        {#each groups.filter((g) => g.id !== r.id) as g (g.id)}
          <button type="button" role="menuitem" onclick={() => moveTo(r.id, g.id)}>{g.label}</button>
        {/each}
      </div>
    {/if}
    {#if r.type === "group" && !collapsed.has(r.id)}
      <ul class="lattice-links-list">
        {#each r.items as child (child.id)}
          {@render item(child, depth + 1)}
        {/each}
      </ul>
    {/if}
  </li>
{/snippet}

<div class="lattice-links-panel lattice-bookmarks" data-testid="bookmarks-panel">
  <div class="lattice-bookmarks-bar">
    <button type="button" data-testid="bookmark-new-group" onclick={() => void newGroup()}>New group</button>
  </div>
  {#if rows.length === 0}
    <p class="lattice-links-empty">No bookmarks yet</p>
  {:else}
    <ul class="lattice-links-list">
      {#each rows as r (r.id)}
        {@render item(r, 0)}
      {/each}
    </ul>
  {/if}
</div>

<style>
  .lattice-bookmark.missing .lattice-bookmark-title {
    opacity: 0.5;
    font-style: italic;
  }
  .lattice-bookmark-row {
    display: flex;
    align-items: center;
    gap: 4px;
  }
  .lattice-bookmark-title {
    flex: 1;
    text-align: left;
    background: none;
    border: 0;
    color: inherit;
    cursor: pointer;
    padding: 2px 4px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .lattice-bookmark-badge {
    font-size: 0.75em;
    opacity: 0.6;
  }
  .lattice-bookmark-actions {
    display: flex;
    gap: 2px;
    opacity: 0.6;
  }
  .lattice-bookmark-actions button,
  .lattice-bookmarks-bar button,
  .lattice-bookmark-menu button {
    font-size: 0.75em;
    background: none;
    border: 1px solid transparent;
    color: inherit;
    cursor: pointer;
  }
  .lattice-bookmark-menu {
    display: flex;
    flex-direction: column;
    margin-left: 12px;
  }
  .lattice-bookmarks-bar {
    padding: 4px 6px;
  }
</style>
