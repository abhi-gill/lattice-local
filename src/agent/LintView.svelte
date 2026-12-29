<script lang="ts">
  // Lint (AGNT-03): native OKF lint result, read-only. Diagnostics grouped by file; a row opens the note at
  // its 1-based line. No edit actions of any kind. Text interpolation only (messages echo vault text).
  import { onMount } from "svelte";
  import { vaultIO } from "./io";
  import { runLint, type LintState } from "./okf/lint-source";
  import type { Diagnostic } from "./okf/lint";
  import type { AgentTabProps } from "./tabs";

  let { services, store, openPath }: AgentTabProps = $props();
  const entry = $derived(store.get<LintState>("lint"));
  const lint = $derived(entry?.data);
  const result = $derived(lint?.result ?? null);

  const WINDOW_THRESHOLD = 500;
  const PAGE = 200;
  let running = $state(false);
  let errorsOnly = $state(false);
  let extra = $state(0);

  const visible = $derived<Diagnostic[]>(
    result ? (errorsOnly ? result.diagnostics.filter((d) => d.severity === "error") : result.diagnostics) : [],
  );
  const windowed = $derived(visible.length > WINDOW_THRESHOLD);
  const shown = $derived(windowed ? visible.slice(0, PAGE + extra) : visible);
  const groups = $derived.by(() => {
    const out: [string, Diagnostic[]][] = [];
    for (const d of shown) {
      const last = out[out.length - 1];
      if (last && last[0] === d.filePath) last[1].push(d);
      else out.push([d.filePath, [d]]); // diagnostics are sorted by file, so groups are contiguous
    }
    return out;
  });

  async function run(): Promise<void> {
    if (running) return;
    running = true;
    extra = 0;
    try {
      await runLint(store, vaultIO(services.vault));
    } finally {
      running = false;
    }
  }

  onMount(() => {
    const s = store.get<LintState>("lint")?.data;
    if (!s || (s.result === null && s.error === undefined)) void run();
  });
</script>

<div class="lattice-lint" data-testid="lint-view">
  <div class="lattice-lint-bar">
    <span data-testid="lint-status">{running ? "Running..." : ""}</span>
    <label><input type="checkbox" data-testid="lint-errors-only" bind:checked={errorsOnly} /> Errors only</label>
    <button type="button" data-testid="lint-run" disabled={running} onclick={() => void run()}>
      {result || lint?.error ? "Re-run" : "Run lint"}
    </button>
  </div>

  {#if lint?.stale}
    <p class="lattice-lint-note" data-testid="lint-stale">Vault changed since last run</p>
  {/if}

  {#if lint?.error}
    <p role="alert" class="lattice-lint-note" data-testid="lint-error">{lint.error}</p>
  {:else if !result}
    <p class="lattice-lint-note" data-testid="lint-summary">{running ? "Running..." : "Not run yet"}</p>
  {:else}
    <p data-testid="lint-summary">
      {result.errorCount} {result.errorCount === 1 ? "error" : "errors"}, {result.warningCount}
      {result.warningCount === 1 ? "warning" : "warnings"} in {result.files}
      {result.files === 1 ? "file" : "files"} ({result.excluded} excluded)
    </p>
    {#if (result.skippedNotUtf8 ?? 0) > 0}
      <p class="lattice-lint-note" data-testid="lint-skipped">{result.skippedNotUtf8} files skipped (not UTF-8)</p>
    {/if}
    {#each groups as [filePath, diags] (filePath)}
      <section data-testid="lint-file" data-path={filePath}>
        <h4>{filePath}</h4>
        <ul>
          {#each diags as d, i (d.ruleId + ":" + d.line + ":" + d.column + ":" + i)}
            <li>
              <button type="button" class="row" data-testid="lint-row" onclick={() => openPath(d.filePath, d.line)}>
                <span class="pos">{d.line}:{d.column}</span>
                <span class="sev sev-{d.severity}">{d.severity}</span>
                <span class="msg">{d.message}</span>
                <span class="rule">{d.ruleId}</span>
              </button>
            </li>
          {/each}
        </ul>
      </section>
    {/each}
    {#if windowed && shown.length < visible.length}
      <button type="button" data-testid="lint-more" onclick={() => (extra += PAGE)}>
        Show more ({visible.length - shown.length} remaining)
      </button>
    {/if}
  {/if}
</div>

<style>
  .lattice-lint {
    padding: 6px 8px;
  }
  .lattice-lint-bar {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 8px;
  }
  .lattice-lint-note {
    opacity: 0.8;
  }
  .lattice-lint h4 {
    margin: 8px 0 2px;
    overflow-wrap: anywhere;
  }
  .lattice-lint ul {
    list-style: none;
    padding: 0;
    margin: 0;
  }
  .row {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    width: 100%;
    background: none;
    border: none;
    padding: 2px 0;
    color: inherit;
    text-align: left;
    cursor: pointer;
    overflow-wrap: anywhere;
  }
  .pos,
  .rule {
    font-size: 0.85em;
    opacity: 0.8;
  }
  .sev {
    font-size: 0.75em;
    padding: 0 4px;
    border: 1px solid currentColor;
    border-radius: 3px;
  }
  .sev-error {
    font-weight: 600;
  }
</style>
