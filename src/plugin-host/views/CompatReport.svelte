<script lang="ts">
  // Settings > Plugins > Compatibility report (PLGN-05 crit 1 & 4; D-01/D-11/D-12/D-13).
  //
  // READ-ONLY, text-only (Svelte, no {@html} — L-09). It adds NO privileged surface and no new
  // plugin_* command (D-04): it renders the honest per-plugin status model from report.ts — the four
  // works/partial/unsupported statuses against the pinned sha256 + API 1.14.4, the measured supported
  // surface, the honest partial reasons, and the live runtime unsupported-hit list (Pattern 3). The
  // release bar is stated plainly: running any plugin is NEVER the gate (D-11).
  import { buildReport, type CompatReport } from "../manifest/report";

  // Allow an injected report for tests; default to the live report (curated manifest + hit log).
  let { report = buildReport() as CompatReport } = $props();
</script>

<section class="lattice-compat-report" data-testid="compat-report">
  <h2>Plugin compatibility</h2>
  <p class="lattice-compat-api" data-testid="compat-api">
    Target Obsidian API <strong>{report.apiVersion}</strong> · {report.implementedCount} implemented API members
  </p>
  <p class="lattice-compat-releasebar" data-testid="compat-releasebar">{report.releaseBar}</p>

  <ul class="lattice-compat-list">
    {#each report.plugins as p (p.id)}
      <li class="lattice-compat-row" data-testid="compat-plugin" data-plugin={p.id} data-status={p.status}>
        <div class="lattice-compat-head">
          <span class="lattice-compat-name" data-testid="compat-name">{p.id}</span>
          <span class="lattice-compat-version">v{p.version}</span>
          <span class="lattice-compat-status" data-testid="compat-status" data-status={p.status}>{p.status}</span>
        </div>

        <p class="lattice-compat-hash" data-testid="compat-hash" title={p.sha256}>
          API {p.apiVersion} · pinned sha256 {p.sha256.slice(0, 12)}…
        </p>
        <p class="lattice-compat-note">{p.note}</p>

        {#if p.supported.length > 0}
          <details class="lattice-compat-supported" data-testid="compat-supported">
            <summary>Supported ({p.supported.length})</summary>
            <ul>
              {#each p.supported as s (s)}<li>{s}</li>{/each}
            </ul>
          </details>
        {/if}

        {#if p.reasons.length > 0}
          <details class="lattice-compat-reasons" data-testid="compat-reasons">
            <summary>Not supported / partial reasons ({p.reasons.length})</summary>
            <ul>
              {#each p.reasons as r (r)}<li>{r}</li>{/each}
            </ul>
          </details>
        {/if}

        <details class="lattice-compat-hits" data-testid="compat-hits">
          <summary>Runtime unsupported-API hits ({p.runtimeHits.length})</summary>
          {#if p.runtimeHits.length === 0}
            <p class="lattice-compat-nohits">No unsupported-API use recorded this session.</p>
          {:else}
            <ul>
              {#each p.runtimeHits as h, i (h.member + ":" + i)}
                <li data-testid="compat-hit" data-kind={h.kind}>
                  <code>obsidian.{h.member}</code> — {h.kind}
                </li>
              {/each}
            </ul>
          {/if}
        </details>

        {#if p.undeclaredUnsupported.length > 0}
          <p class="lattice-compat-escape" role="alert" data-testid="compat-undeclared">
            Undeclared unsupported API used at runtime (not in the baseline — report this):
            {p.undeclaredUnsupported.join(", ")}
          </p>
        {/if}
      </li>
    {/each}
  </ul>
</section>

<style>
  .lattice-compat-report {
    display: flex;
    flex-direction: column;
    gap: var(--size-4-2, 8px);
    color: var(--text-normal, var(--fg));
  }
  .lattice-compat-report h2 {
    margin: 0;
    font-size: var(--font-ui-larger, 16px);
  }
  .lattice-compat-api {
    margin: 0;
    font-size: var(--font-ui-small, 12px);
    color: var(--text-muted, var(--fg-dim));
  }
  .lattice-compat-releasebar {
    margin: 0;
    font-size: var(--font-ui-small, 12px);
    color: var(--text-muted, var(--fg-dim));
    border-left: 2px solid var(--background-modifier-border, var(--border));
    padding-left: var(--size-4-2, 8px);
  }
  .lattice-compat-list {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: var(--size-4-2, 8px);
  }
  .lattice-compat-row {
    display: flex;
    flex-direction: column;
    gap: var(--size-2-2, 4px);
    border: 1px solid var(--background-modifier-border, var(--border));
    border-radius: var(--radius-m, 6px);
    padding: var(--size-4-2, 8px);
  }
  .lattice-compat-head {
    display: flex;
    align-items: baseline;
    gap: var(--size-2-3, 6px);
  }
  .lattice-compat-name {
    font-weight: 600;
  }
  .lattice-compat-version {
    font-size: var(--font-ui-small, 12px);
    color: var(--text-muted, var(--fg-dim));
  }
  .lattice-compat-status {
    margin-left: auto;
    font-size: var(--font-ui-smaller, 11px);
    text-transform: uppercase;
    letter-spacing: 0.04em;
    padding: 0 var(--size-2-2, 4px);
    border-radius: var(--radius-s, 4px);
    border: 1px solid var(--background-modifier-border, var(--border));
  }
  .lattice-compat-status[data-status="works"] {
    color: var(--color-green, #3a9b57);
  }
  .lattice-compat-status[data-status="partial"] {
    color: var(--color-yellow, #c9a227);
  }
  .lattice-compat-status[data-status="unsupported"] {
    color: var(--color-red, #d33);
  }
  .lattice-compat-hash {
    margin: 0;
    font-family: var(--font-monospace);
    font-size: var(--font-ui-smaller, 11px);
    color: var(--text-faint, var(--fg-dim));
  }
  .lattice-compat-note {
    margin: 0;
    font-size: var(--font-ui-small, 12px);
    color: var(--text-muted, var(--fg-dim));
  }
  .lattice-compat-report summary {
    cursor: pointer;
    font-size: var(--font-ui-small, 12px);
  }
  .lattice-compat-report details ul {
    margin: var(--size-2-2, 4px) 0 0;
    padding-left: var(--size-4-4, 16px);
    font-size: var(--font-ui-smaller, 11px);
    color: var(--text-muted, var(--fg-dim));
  }
  .lattice-compat-nohits {
    margin: var(--size-2-2, 4px) 0 0;
    font-size: var(--font-ui-smaller, 11px);
    color: var(--text-faint, var(--fg-dim));
  }
  .lattice-compat-escape {
    margin: 0;
    font-size: var(--font-ui-small, 12px);
    color: var(--text-error, var(--danger));
  }
</style>
