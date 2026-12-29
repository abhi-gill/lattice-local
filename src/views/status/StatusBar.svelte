<script lang="ts">
  // NAV-10: live word/character count for the active markdown note. Hidden when none is active.
  import { onMount } from "svelte";
  import { createStatusTracker, type TextStats } from "./wordcount";

  let stats = $state.raw<TextStats | null>(null);

  onMount(() => createStatusTracker((s) => (stats = s)));
</script>

{#if stats}
  <div class="lattice-statusbar" data-testid="status-bar" aria-live="off">
    <span data-testid="status-words">{stats.words} {stats.words === 1 ? "word" : "words"}</span>
    <span data-testid="status-chars">{stats.characters} {stats.characters === 1 ? "character" : "characters"}</span>
    {#if stats.selection}<span data-testid="status-selection">(selection)</span>{/if}
  </div>
{/if}
