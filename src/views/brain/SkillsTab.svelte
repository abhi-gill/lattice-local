<script lang="ts">
  // Skills tab: DISPLAY ONLY. A skill is text written for an agent; this app never runs, sends or copies it into a
  // prompt (D-15). Names, descriptions and bodies are untrusted: text nodes only. The only buttons are Refresh.
  // Each skill is a native <details>: expanding it fetches and shows the body as text.
  import { onDestroy } from "svelte";
  import { getBrainSkill, listBrainSkills } from "../../ipc/brain";
  import type { BrainSkill } from "../../ipc/brain-types";
  import type { BrainStore, BrainTarget } from "./brain-store";
  import { readErrorMessage, sanitizeForDisplay, skillSummary } from "./pages-model";

  let { store }: { store: BrainStore } = $props();

  // svelte-ignore state_referenced_locally
  let target = $state.raw<BrainTarget | null>(store.captureTarget());
  let skills = $state<BrainSkill[]>([]);
  let bodies = $state<Record<string, { text: string; stale: boolean } | "error">>({});
  let loading = $state(false);
  let loaded = $state(false);
  let error = $state<string | null>(null);
  let generation = 0;
  let alive = true;
  onDestroy(() => (alive = false));

  async function refresh() {
    const gen = ++generation;
    target = store.captureTarget();
    skills = [];
    bodies = {};
    error = null;
    if (!target) return;
    const t = target;
    loading = true;
    try {
      const res = await listBrainSkills(t.brainId);
      if (!alive || gen !== generation) return;
      skills = res;
    } catch (e) {
      if (!alive || gen !== generation) return;
      error = readErrorMessage(e, "skills");
    } finally {
      if (alive && gen === generation) {
        loading = false;
        loaded = true;
      }
    }
  }

  async function expand(s: BrainSkill, e: Event) {
    if (!(e.currentTarget as HTMLDetailsElement).open || !target || bodies[s.id]) return;
    if (s.body !== null) {
      bodies[s.id] = { text: s.body, stale: s.stale };
      return;
    }
    const gen = generation;
    const t = target;
    try {
      const full = await getBrainSkill(t.brainId, s.id);
      if (!alive || gen !== generation) return;
      bodies[s.id] = { text: full.body ?? "", stale: full.stale };
    } catch {
      if (!alive || gen !== generation) return;
      bodies[s.id] = "error";
    }
  }

  void refresh();
</script>

<div class="lattice-brain-skills" data-testid="brain-skills-tab">
  <p class="lattice-brain-note" data-testid="brain-skills-header">Read-only: skills are displayed, never run</p>
  {#if target}<p class="lattice-brain-note" data-testid="brain-skills-brain">Skills in: {target.brainName}</p>{/if}
  <div><button type="button" data-testid="brain-skills-refresh" disabled={loading} onclick={() => void refresh()}>Refresh</button></div>
  {#if error}<p class="lattice-brain-note" role="alert" data-testid="brain-skills-error">{error}</p>{/if}
  {#if skills.length > 0}
    <ul class="lattice-links-list" data-testid="brain-skills-list">
      {#each skills as s (s.id)}
        {@const sum = skillSummary(s)}
        {@const body = bodies[s.id]}
        <li data-testid="brain-skill">
          <details ontoggle={(e) => void expand(s, e)}>
            <summary>
              <span data-testid="brain-skill-name">{sum.name}</span>
              {#if s.stale}<span class="lattice-brain-flag" data-testid="brain-skill-stale">stale (offline copy)</span>{/if}
              {#if sum.blurb}<span class="lattice-brain-note" data-testid="brain-skill-desc">{sum.blurb}</span>{/if}
            </summary>
            {#if body === "error"}
              <p class="lattice-brain-note" role="alert">Could not load skill.</p>
            {:else if body}
              {#if body.stale}<span class="lattice-brain-flag" data-testid="brain-skill-body-stale">stale (offline copy)</span>{/if}
              <pre class="lattice-brain-body" data-testid="brain-skill-body">{sanitizeForDisplay(body.text)}</pre>
            {/if}
          </details>
        </li>
      {/each}
    </ul>
  {:else if loaded && !loading && !error}
    <p class="lattice-links-empty" data-testid="brain-skills-empty">No skills</p>
  {/if}
</div>

<style>
  .lattice-brain-skills {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .lattice-brain-note {
    margin: 0;
    font-size: 0.8em;
    opacity: 0.75;
    overflow-wrap: anywhere;
  }
  .lattice-brain-flag {
    font-size: 0.75em;
    border: 1px solid currentColor;
    border-radius: 3px;
    padding: 0 4px;
    opacity: 0.8;
  }
  .lattice-brain-body {
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    font-size: 0.85em;
    margin: 0;
  }
  summary {
    cursor: pointer;
    overflow-wrap: anywhere;
  }
</style>
