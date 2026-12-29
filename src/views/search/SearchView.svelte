<script lang="ts" module>
  import { cancelSearch, startSearch } from "../../ipc/search";
  import { SearchModel } from "./search-model";

  // One model per app session: the sidebar remounts panels on tab switches and the query must survive.
  let shared: SearchModel | null = null;
  function sharedModel(): SearchModel {
    shared ??= new SearchModel({ start: startSearch, cancel: cancelSearch });
    return shared;
  }
</script>

<script lang="ts">
  // NAV-05: vault-wide content search. Previews are untrusted note text: rendered only as text nodes.
  import { onDestroy } from "svelte";
  import { revealRange } from "../../editor/links/follow";
  import { MarkdownViewModel } from "../../app/Workspace";
  import type { SearchMatch } from "../../ipc/types";
  import type { SidebarPanelProps } from "../sidebar/registry";
  import { highlightSegments, lineColumn } from "./search-model";

  let { services }: SidebarPanelProps = $props();

  const model = sharedModel();
  let rev = $state(0);
  const off = model.subscribe(() => rev++);
  onDestroy(off);

  let query = $state(model.query);

  const snap = $derived.by(() => {
    void rev;
    return {
      results: model.results.slice(),
      status: model.status,
      summary: model.summary(),
      error: model.error,
      collapsed: new Set(model.collapsed),
      matchCase: model.matchCase,
      regex: model.regex,
    };
  });

  const baseName = (p: string) => p.slice(p.lastIndexOf("/") + 1).replace(/\.md$/i, "");
  const folderOf = (p: string) => (p.includes("/") ? p.slice(0, p.lastIndexOf("/")) : "");

  async function openMatch(path: string, m: SearchMatch) {
    const file = services.vault.getFileByPath(path);
    if (!file) return;
    const line0 = Math.max(m.line - 1, 0);
    let col = m.col;
    if (file.extension === "md") {
      try {
        const entry = await services.bufferStore.get(file);
        const doc = (entry.view?.state ?? entry.state).doc;
        col = lineColumn(doc.line(Math.min(line0, doc.lines - 1) + 1).text, m);
      } catch {
        col = m.col;
      }
    }
    const leaf = await services.workspace.openFile(file, { line: line0, col, len: m.len });
    const view = leaf.view;
    if (view instanceof MarkdownViewModel && view.entry.view) {
      // An already-mounted editor never runs the mount-time cursor handoff, so select now.
      revealRange(view.entry.view, line0, col, m.len);
      view.entry.view.focus();
      view.pendingCursor = null;
    }
  }
</script>

<div class="lattice-search" data-testid="search-view">
  <div class="lattice-search-bar">
    <input
      class="lattice-search-input"
      data-testid="search-input"
      type="text"
      placeholder="Search..."
      aria-label="Search vault"
      spellcheck="false"
      bind:value={query}
      oninput={() => model.setQuery(query)}
      onkeydown={(e) => {
        if (e.key === "Enter" && !e.isComposing) model.rerun();
      }}
    />
    <button
      type="button"
      class="lattice-search-toggle"
      class:active={snap.matchCase}
      aria-pressed={snap.matchCase}
      aria-label="Match case"
      title="Match case"
      data-testid="search-case"
      onclick={() => model.setMatchCase(!model.matchCase)}>Aa</button
    >
    <button
      type="button"
      class="lattice-search-toggle"
      class:active={snap.regex}
      aria-pressed={snap.regex}
      aria-label="Use regular expression"
      title="Use regular expression"
      data-testid="search-regex"
      onclick={() => model.setRegex(!model.regex)}>.*</button
    >
  </div>
  {#if snap.status === "error"}
    <div class="lattice-search-error" role="alert" data-testid="search-error">{snap.error}</div>
  {:else if snap.summary}
    <div class="lattice-search-summary" data-testid="search-summary" aria-live="polite">{snap.summary}</div>
  {/if}
  <div class="lattice-search-results" data-testid="search-results">
    {#each snap.results as group (group.path)}
      {@const isCollapsed = snap.collapsed.has(group.path)}
      <div class="lattice-search-group" data-testid="search-group" data-path={group.path}>
        <button
          type="button"
          class="lattice-search-file"
          aria-expanded={!isCollapsed}
          title={group.path}
          onclick={() => model.toggleGroup(group.path)}
        >
          <span class="lattice-search-caret" aria-hidden="true">{isCollapsed ? "▸" : "▾"}</span>
          <span class="lattice-search-name">{baseName(group.path)}</span>
          {#if folderOf(group.path)}<span class="lattice-search-folder">{folderOf(group.path)}</span>{/if}
          <span class="lattice-search-count">{group.matches.length}</span>
        </button>
        {#if !isCollapsed}
          {#each group.matches as m (m.line + ":" + m.col)}
            <button type="button" class="lattice-search-match" data-testid="search-match" onclick={() => void openMatch(group.path, m)}>
              <span class="lattice-search-line">{m.line}</span>
              <span class="lattice-search-preview"
                >{#each highlightSegments(m.preview, m.col, m.len) as seg, k (k)}{#if seg.match}<mark>{seg.text}</mark>{:else}{seg.text}{/if}{/each}</span
              >
            </button>
          {/each}
        {/if}
      </div>
    {/each}
    {#if snap.status === "done" && snap.results.length === 0}
      <div class="lattice-search-empty">No results</div>
    {/if}
  </div>
</div>
