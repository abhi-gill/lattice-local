// Cost per client: join cost records (one per fleet per month, the shape LCC-07 settled on) with the client registry by
// fleet, and build one row per client per month. Two different things are kept apart and never mixed:
//   - the API list-price equivalent of the usage (`api-list-equivalent`): what the tokens would cost at list price on the
//     API. It is a measure of usage, not of spend, and it is shown in its own column;
//   - billed spend (`billed`): what a provider actually charged. Spend, % of fee and margin come from billed figures only.
// A subscription fleet has no billed source, so its spend is "no billed source", never a number. Pure; no IO. Never converts
// currency and never turns missing data into 0.
import { PRICES, PRICE_TABLE_VERSION, priceTokens, type ModelPrice, type TokenUsage } from "./price-table";

const CLAMP = 200;
const clamp = (s: string): string => (s.length > CLAMP ? s.slice(0, CLAMP) : s);

/** What the cost model needs from a client. LCC-01's `Client` has these fields, so a registry can be passed as is. */
export interface CostClient {
  slug: string;
  client: string;
  fleet: string;
  /** Monthly fee in `currency`. */
  fee: number;
  currency: string;
}

export type Basis = "api-list-equivalent" | "billed";

/** One basis of one record. `usd: null` = no figure from that source. */
export interface CostEntry {
  basis: Basis;
  usd: number | null;
  source: string;
  confidence: string;
  price_table: string | null;
}

export interface CostRecord {
  fleet: string;
  /** YYYY-MM (UTC). */
  month: string;
  /** Which days of the month the figures cover; `partial` is true when `days_covered < days_in_month`. */
  days_covered: number;
  days_in_month: number;
  partial: boolean;
  tokens: TokenUsage[];
  /** One entry per basis. */
  cost: CostEntry[];
  generated_at: string | null;
}

export interface CostError {
  /** 1-based line of the cost file, or a record label. */
  where: string;
  message: string;
}

export type NoSpend = "no billed source" | "no data";

export interface CostRow {
  slug: string;
  client: string;
  month: string;
  /** API list-price equivalent of the usage, USD: usage, not spend. "no data" when there is no record or no price. */
  listEquivalent: number | "no data";
  listSource: string | null;
  listConfidence: string | null;
  /** Price table version behind a list-price figure computed here; null when the record carried the number. */
  priceTable: string | null;
  /** Billed spend, USD. A subscription fleet has "no billed source"; a month with no record has "no data". Never 0 for missing. */
  spend: number | NoSpend;
  fee: number;
  feeCurrency: string;
  /** Spend as a percentage of the fee. Billed spend only; the same words as `spend` when there is none. */
  percentOfFee: number | "n/a" | NoSpend | "currency mismatch";
  /** Fee minus billed spend. Billed spend only. */
  margin: number | NoSpend | "currency mismatch";
  /** What `spend` is: "billed", or why there is no spend figure. */
  label: "billed" | NoSpend;
  billedSource: string | null;
  partial: boolean;
  daysCovered: number | null;
  daysInMonth: number | null;
  /** Things worth showing next to the numbers (unpriced model, price table version differs, partial month, ...). */
  notes: string[];
}

const MONTH = /^\d{4}-(0[1-9]|1[0-2])$/;
const validName = (s: string): boolean => /^[a-z0-9_-]{1,64}$/.test(s);
const isCount = (v: unknown): v is number => typeof v === "number" && Number.isFinite(v) && v >= 0;
const isDays = (v: unknown, max: number): v is number => typeof v === "number" && Number.isInteger(v) && v >= 1 && v <= max;
const isObj = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null && !Array.isArray(v);

function parseEntry(v: unknown): { entry: CostEntry } | { error: string } {
  if (!isObj(v)) return { error: "a cost entry must be an object" };
  if (v.basis !== "api-list-equivalent" && v.basis !== "billed") return { error: "cost.basis must be api-list-equivalent or billed" };
  if (v.usd !== null && !isCount(v.usd)) return { error: `${v.basis} usd must be a number of 0 or more, or null` };
  return {
    entry: {
      basis: v.basis,
      usd: v.usd as number | null,
      source: typeof v.source === "string" ? clamp(v.source) : "unknown",
      confidence: typeof v.confidence === "string" ? clamp(v.confidence) : "unknown",
      price_table: typeof v.price_table === "string" ? clamp(v.price_table) : null,
    },
  };
}

/** Validate one parsed record. Returns the record or the reason it is malformed. */
export function parseCostRecord(v: unknown): { record: CostRecord } | { error: string } {
  if (!isObj(v)) return { error: "not an object" };
  if (typeof v.fleet !== "string" || !validName(v.fleet)) return { error: "fleet must be 1-64 characters of a-z, 0-9, _ or -" };
  if (typeof v.month !== "string" || !MONTH.test(v.month)) return { error: "month must be YYYY-MM" };
  if (!isDays(v.days_in_month, 31)) return { error: "days_in_month must be a whole number from 1 to 31" };
  if (!isDays(v.days_covered, v.days_in_month)) return { error: "days_covered must be a whole number from 1 to days_in_month" };
  const partial = v.days_covered < v.days_in_month;
  if (typeof v.partial !== "boolean" || v.partial !== partial) return { error: "partial must be true exactly when days_covered < days_in_month" };
  if (!Array.isArray(v.tokens)) return { error: "tokens must be a list" };
  const tokens: TokenUsage[] = [];
  for (const t of v.tokens) {
    if (!isObj(t) || typeof t.model !== "string" || t.model === "") return { error: "each tokens entry needs a model" };
    if (![t.messages, t.input, t.output, t.cache_read, t.cache_write].every(isCount)) {
      return { error: `token counts for ${clamp(t.model)} must be numbers of 0 or more` };
    }
    tokens.push({
      model: clamp(t.model),
      messages: t.messages as number,
      input: t.input as number,
      output: t.output as number,
      cache_read: t.cache_read as number,
      cache_write: t.cache_write as number,
    });
  }
  if (!Array.isArray(v.cost)) return { error: "cost must be a list with one entry per basis" };
  const cost: CostEntry[] = [];
  for (const e of v.cost) {
    const r = parseEntry(e);
    if ("error" in r) return r;
    if (cost.some((c) => c.basis === r.entry.basis)) return { error: `cost has two ${r.entry.basis} entries` };
    cost.push(r.entry);
  }
  return {
    record: {
      fleet: v.fleet,
      month: v.month,
      days_covered: v.days_covered,
      days_in_month: v.days_in_month,
      partial,
      tokens,
      cost,
      generated_at: typeof v.generated_at === "string" ? clamp(v.generated_at) : null,
    },
  };
}

/** Parse a cost file: one JSON record per line. A bad line is an error row; the others still load. */
export function parseCostLines(text: string): { records: CostRecord[]; errors: CostError[] } {
  const records: CostRecord[] = [];
  const errors: CostError[] = [];
  text.split(/\r?\n/).forEach((line, i) => {
    if (line.trim() === "") return;
    let value: unknown;
    try {
      value = JSON.parse(line);
    } catch {
      errors.push({ where: `line ${i + 1}`, message: "not valid JSON" });
      return;
    }
    const r = parseCostRecord(value);
    if ("error" in r) errors.push({ where: `line ${i + 1}`, message: r.error });
    else records.push(r.record);
  });
  return { records, errors };
}

export interface CostInputs {
  clients: CostClient[];
  records: CostRecord[];
  /** Months to show (YYYY-MM). Default: every month that has a record. */
  months?: string[];
  prices?: Readonly<Record<string, ModelPrice>>;
  priceTable?: string;
}

const round2 = (n: number): number => Math.round(n * 100) / 100;
const entryOf = (rec: CostRecord, basis: Basis): CostEntry | undefined => rec.cost.find((c) => c.basis === basis);

/** One row per client per month, sorted by client then month. */
export function buildCostRows(inputs: CostInputs): { rows: CostRow[]; errors: CostError[] } {
  const prices = inputs.prices ?? PRICES;
  const table = inputs.priceTable ?? PRICE_TABLE_VERSION;
  const errors: CostError[] = [];

  // One record per fleet and month: the newest generated_at wins, the rest are reported.
  const byKey = new Map<string, CostRecord>();
  const ordered = [...inputs.records].sort((a, b) => (b.generated_at ?? "").localeCompare(a.generated_at ?? ""));
  for (const r of ordered) {
    const key = `${r.fleet}|${r.month}`;
    if (byKey.has(key)) errors.push({ where: `${r.fleet} ${r.month}`, message: "duplicate record ignored (the newest generated_at is used)" });
    else byKey.set(key, r);
  }
  const months = [...new Set(inputs.months ?? inputs.records.map((r) => r.month))].filter((m) => MONTH.test(m)).sort();

  const rows: CostRow[] = [];
  const clients = [...inputs.clients].sort((a, b) => a.slug.localeCompare(b.slug));
  for (const c of clients) {
    for (const month of months) {
      const rec = byKey.get(`${c.fleet}|${month}`);
      const base = { slug: c.slug, client: c.client, month, fee: c.fee, feeCurrency: c.currency };
      if (!rec) {
        rows.push({
          ...base,
          listEquivalent: "no data",
          listSource: null,
          listConfidence: null,
          priceTable: null,
          spend: "no data",
          percentOfFee: "no data",
          margin: "no data",
          label: "no data",
          billedSource: null,
          partial: false,
          daysCovered: null,
          daysInMonth: null,
          notes: [],
        });
        continue;
      }
      const notes: string[] = [];

      // API list-price equivalent: the record's number, or priced here from its token counts. Usage, not spend.
      const list = entryOf(rec, "api-list-equivalent");
      let listEquivalent: number | "no data" = "no data";
      let usedTable: string | null = null;
      if (list && list.usd !== null) listEquivalent = round2(list.usd);
      else if (list || rec.tokens.length > 0) {
        const priced = priceTokens(rec.tokens, prices);
        if (priced === null) notes.push("a model in the token counts has no price, so there is no list-price figure");
        else {
          listEquivalent = priced;
          usedTable = table;
          if (list?.price_table != null && list.price_table !== table) notes.push(`record names price table ${list.price_table}, priced with ${table}`);
        }
      }

      // Billed spend: only a billed entry with a number counts. No entry, or a null one, means there is no billed source.
      const billed = entryOf(rec, "billed");
      const spend: number | NoSpend = billed && billed.usd !== null ? round2(billed.usd) : "no billed source";
      const mismatch = c.currency !== "USD";
      if (typeof spend === "number" && mismatch) notes.push(`spend is USD, fee is ${c.currency}: not compared`);
      if (rec.partial) notes.push(`partial month: ${rec.days_covered} of ${rec.days_in_month} days`);

      rows.push({
        ...base,
        listEquivalent,
        listSource: list ? list.source : null,
        listConfidence: list ? list.confidence : null,
        priceTable: listEquivalent === "no data" ? null : usedTable,
        spend,
        percentOfFee: typeof spend !== "number" ? spend : mismatch ? "currency mismatch" : c.fee === 0 ? "n/a" : round2((spend / c.fee) * 100),
        margin: typeof spend !== "number" ? spend : mismatch ? "currency mismatch" : round2(c.fee - spend),
        label: typeof spend === "number" ? "billed" : "no billed source",
        billedSource: typeof spend === "number" && billed ? billed.source : null,
        partial: rec.partial,
        daysCovered: rec.days_covered,
        daysInMonth: rec.days_in_month,
        notes,
      });
    }
  }
  return { rows, errors };
}
