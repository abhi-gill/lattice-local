<script lang="ts">
  // Cost per client (LCC-08): one row per client per month. Read-only: a table and nothing that writes. Text interpolation only.
  // Two different things sit side by side and are never mixed. "API list-price equivalent (usage, not spend)" is what the
  // usage would cost at list price on the API. Spend, % of fee and margin come from billed figures only: a subscription
  // fleet has no billed source, so it shows "no billed source", not a number. Missing data says "no data".
  import type { CostError, CostRow } from "../../agent/costs/cost-model";
  import { PRICE_TABLE_NOTE } from "../../agent/costs/price-table";

  let { rows, errors = [] }: { rows: CostRow[]; errors?: CostError[] } = $props();

  const money = (n: number, currency: string) => {
    try {
      return new Intl.NumberFormat("en-US", { style: "currency", currency }).format(n);
    } catch {
      return `${n.toFixed(2)} ${currency}`;
    }
  };
  const pct = (v: CostRow["percentOfFee"]) => (typeof v === "number" ? `${v}%` : v);
  const margin = (r: CostRow) => (typeof r.margin === "number" ? money(r.margin, r.feeCurrency) : r.margin);
</script>

<div class="lattice-costs" data-testid="costs-view">
  {#if rows.length === 0}
    <p class="lattice-costs-empty" data-testid="costs-empty">No clients or months to show</p>
  {:else}
    <table>
      <thead>
        <tr>
          <th>Client</th>
          <th>Month</th>
          <th data-testid="costs-list-heading">API list-price equivalent (usage, not spend)</th>
          <th>Spend (billed)</th>
          <th>Fee</th>
          <th>% of fee</th>
          <th>Margin</th>
          <th>Basis</th>
        </tr>
      </thead>
      <tbody>
        {#each rows as r (r.slug + r.month)}
          <tr data-testid="cost-row-{r.slug}-{r.month}" data-label={r.label}>
            <td>{r.client}</td>
            <td>
              {r.month}
              {#if r.partial}<span class="badge" data-testid="cost-partial">partial: {r.daysCovered} of {r.daysInMonth} days</span>{/if}
            </td>
            <td data-testid="cost-list">
              {typeof r.listEquivalent === "number" ? money(r.listEquivalent, "USD") : r.listEquivalent}
              {#if typeof r.listEquivalent === "number"}
                <span class="detail" title={PRICE_TABLE_NOTE}>{r.priceTable ?? r.listSource ?? ""}</span>
              {/if}
            </td>
            <td data-testid="cost-spend">{typeof r.spend === "number" ? money(r.spend, "USD") : r.spend}</td>
            <td>{money(r.fee, r.feeCurrency)}</td>
            <td data-testid="cost-pct">{pct(r.percentOfFee)}</td>
            <td data-testid="cost-margin" class:negative={typeof r.margin === "number" && r.margin < 0}>{margin(r)}</td>
            <td>
              <span class="badge label-{r.label.replace(' ', '-')}" data-testid="cost-label" title={r.billedSource ?? ""}>{r.label}</span>
              {#each r.notes as n (n)}<span class="detail" data-testid="cost-note">{n}</span>{/each}
            </td>
          </tr>
        {/each}
      </tbody>
    </table>
    {#if rows.some((r) => typeof r.listEquivalent === "number")}
      <p class="detail" data-testid="costs-list-note">{PRICE_TABLE_NOTE}</p>
    {/if}
  {/if}
  {#if errors.length > 0}
    <details class="lattice-costs-problems" data-testid="costs-problems">
      <summary>Problems ({errors.length})</summary>
      <ul>
        {#each errors as e, i (e.where + i)}
          <li>{e.where}: {e.message}</li>
        {/each}
      </ul>
    </details>
  {/if}
</div>

<style>
  .lattice-costs {
    padding: 6px 8px;
  }
  .lattice-costs-empty {
    opacity: 0.7;
  }
  table {
    border-collapse: collapse;
    width: 100%;
  }
  th,
  td {
    text-align: left;
    padding: 2px 8px;
    vertical-align: top;
  }
  .negative {
    font-weight: 600;
  }
  .badge {
    font-size: 0.75em;
    padding: 0 4px;
    border: 1px solid currentColor;
    border-radius: 3px;
  }
  .label-no-billed-source,
  .label-no-data {
    opacity: 0.7;
    border-style: dashed;
  }
  .detail {
    font-size: 0.85em;
    opacity: 0.85;
    margin-left: 4px;
  }
</style>
