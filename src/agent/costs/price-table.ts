// Versioned price table for the cost estimate. UNVERIFIED LIST PRICES: these numbers are placeholders in the right
// shape and order of magnitude, not checked against a provider price list (LCC-07: "the prices were not verified").
// A figure priced from this table is the API list-price equivalent of usage: it must never be shown as spend. Edit the version
// when the numbers change.
export const PRICE_TABLE_VERSION = "unverified-list-prices-2026-11";
export const PRICE_TABLE_NOTE = "Unverified list prices: what this usage would cost on the API. Usage, not spend, and not a bill.";

/** USD per million tokens, by token class (cache reads and writes are priced separately: reads are ~97% of tokens). */
export interface ModelPrice {
  input: number;
  output: number;
  cacheRead: number;
  cacheWrite: number;
}

export const PRICES: Readonly<Record<string, ModelPrice>> = {
  "claude-opus-5-5": { input: 15, output: 75, cacheRead: 1.5, cacheWrite: 18.75 },
  "claude-sonnet-5-5": { input: 3, output: 15, cacheRead: 0.3, cacheWrite: 3.75 },
  "claude-haiku-5-5": { input: 1, output: 5, cacheRead: 0.1, cacheWrite: 1.25 },
};

export interface TokenUsage {
  model: string;
  messages: number;
  input: number;
  output: number;
  cache_read: number;
  cache_write: number;
}

/** USD for a set of per-model token counts, or null when any model has no price (never a partial sum). */
export function priceTokens(tokens: TokenUsage[], prices: Readonly<Record<string, ModelPrice>> = PRICES): number | null {
  let usd = 0;
  for (const t of tokens) {
    const p = Object.prototype.hasOwnProperty.call(prices, t.model) ? prices[t.model] : undefined;
    if (!p) return null;
    usd += (t.input * p.input + t.output * p.output + t.cache_read * p.cacheRead + t.cache_write * p.cacheWrite) / 1_000_000;
  }
  return Math.round(usd * 100) / 100;
}
