<script lang="ts">
  // How much of the owner's week the event log covers (LCC-19; design 9.4). The collector records only while Lattice runs,
  // so the gaps are shown, never hidden: "recorded 82% of this week · 2 gaps". Read-only: one events_week call per
  // overlapping UTC week, parsed and measured by the pure LCC-06 reader.
  import { onMount, onDestroy } from "svelte";
  import { eventsWeek } from "../../ipc/event-log";
  import { parseEventLog } from "../../agent/events/event-log";
  import { weeklyCoverage } from "../../agent/events/weekly-summary";
  import { OWNER_TIME_ZONE, ownerWeek, weeksOverlapping } from "../../agent/events/week";
  import type { Gap } from "../../agent/events/types";

  let { now = () => new Date(), refreshMs = 300_000 }: { now?: () => Date; refreshMs?: number } = $props();

  let pct = $state<number | null>(null);
  let gaps = $state<Gap[]>([]);
  let unavailable = $state(false);
  let open = $state(false);
  let timer: ReturnType<typeof setInterval> | undefined;

  const REASON: Record<Gap["reason"], string> = {
    "collector-off": "Lattice was not recording",
    "bridge-error": "the bridge could not read the fleets",
    capped: "the week's log reached its size cap",
  };
  const fmt = new Intl.DateTimeFormat("en-US", {
    timeZone: OWNER_TIME_ZONE,
    weekday: "short",
    hour: "2-digit",
    minute: "2-digit",
    hourCycle: "h23",
  });
  const span = (g: Gap) => `${fmt.format(new Date(g.from))} – ${fmt.format(new Date(g.to))}`;

  export async function load(): Promise<void> {
    try {
      const t = now();
      const week = ownerWeek(t);
      const to = new Date(Math.min(week.to.getTime(), t.getTime()));
      if (to.getTime() <= week.from.getTime()) return;
      const texts = await Promise.all(weeksOverlapping({ from: week.from, to }).map((w) => eventsWeek(w)));
      const read = parseEventLog(...texts.filter((x): x is string => typeof x === "string"));
      const c = weeklyCoverage(read, { from: week.from, to });
      pct = Math.floor((c.observedMs / c.totalMs) * 100);
      gaps = c.gaps;
      unavailable = false;
    } catch {
      unavailable = true;
    }
  }

  // The gaps list closes on its close button, on Escape, and on a press outside it. The opener's own presses are not
  // "outside" (they toggle), so a press on the opener never closes the list and reopens it. Focus returns to the opener
  // when the list closes by its button or by Escape. The document listeners exist only while the list is open: the
  // effect's cleanup removes them on close and on destroy.
  let openerEl = $state<HTMLButtonElement | null>(null);
  let listEl = $state<HTMLElement | null>(null);

  function close(restoreFocus: boolean): void {
    open = false;
    if (restoreFocus) openerEl?.focus();
  }

  function onKeydown(e: KeyboardEvent): void {
    if (e.key === "Escape") {
      e.preventDefault();
      close(true);
    }
  }

  function onPointerdown(e: Event): void {
    const t = e.target as Node | null;
    if (listEl?.contains(t) || openerEl?.contains(t)) return;
    close(false);
  }

  $effect(() => {
    if (!open) return;
    document.addEventListener("keydown", onKeydown);
    document.addEventListener("pointerdown", onPointerdown);
    return () => {
      document.removeEventListener("keydown", onKeydown);
      document.removeEventListener("pointerdown", onPointerdown);
    };
  });

  onMount(() => {
    void load();
    timer = setInterval(() => void load(), refreshMs);
  });
  onDestroy(() => clearInterval(timer));
</script>

{#if unavailable}
  <span class="fcc-ts" data-testid="event-coverage">event log unavailable</span>
{:else if pct !== null}
  <span class="fcc-ts" data-testid="event-coverage" title="Share of this week (Monday 00:00 Chicago time until now) that Lattice recorded fleet, agent and brain changes">
    recorded {pct}% of this week
  </span>
  {#if gaps.length}
    <button class="fcc-btn ec-gaps" bind:this={openerEl} onclick={() => (open = !open)} aria-expanded={open} aria-controls="ec-gaps-list" data-testid="event-gaps-toggle">
      {gaps.length} gap{gaps.length === 1 ? "" : "s"}
    </button>
  {/if}
  {#if open && gaps.length}
    <div class="ec-list" id="ec-gaps-list" role="region" aria-label="Recording gaps" bind:this={listEl} data-testid="event-gaps-panel">
      <button type="button" class="ec-close" onclick={() => close(true)} aria-label="Close recording gaps" data-testid="event-gaps-close">✕</button>
      <ul class="ec-items" data-testid="event-gaps">
        {#each gaps as g (g.from)}
          <li>{span(g)}: {REASON[g.reason]}</li>
        {/each}
      </ul>
    </div>
  {/if}
{/if}

<style>
  .ec-list {
    position: absolute;
    right: 1rem;
    top: 2.5rem;
    z-index: 5;
    margin: 0;
    padding: 0.25rem 0.75rem 0.5rem 0.75rem;
    background: var(--bg-side);
    border: 1px solid var(--border);
    border-radius: 6px;
    font-size: 0.8rem;
  }
  .ec-items {
    margin: 0;
    padding-left: 1.25rem;
  }
  /* The same look as the close button of the Bridge and Notifications panels (bs-btn, al-btn), with theme tokens only. */
  .ec-close {
    display: block;
    margin: 0 0 0.25rem auto;
    font: inherit;
    font-size: 0.8em;
    padding: 2px 10px;
    border: 1px solid var(--border);
    border-radius: 5px;
    background: var(--bg);
    color: var(--fg);
    cursor: pointer;
  }
  .ec-close:hover {
    border-color: var(--accent);
  }
  .ec-close:focus-visible {
    outline: 1px solid var(--accent);
    outline-offset: 1px;
  }
</style>
