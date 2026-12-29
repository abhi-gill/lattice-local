import { Channel, invoke } from "@tauri-apps/api/core";
import type { SearchEvent, SearchOptions } from "./types";

/**
 * Start a vault-wide content search. Results stream over a Channel (never an event) and the promise
 * resolves with the search id as soon as Rust has started it. Starting a new search cancels the previous
 * one, so callers should ignore events whose id is not the latest. Rejects for an invalid regex, an
 * over-long query or when no vault is open.
 */
export async function startSearch(
  query: string,
  options: SearchOptions,
  onEvent: (event: SearchEvent) => void,
): Promise<number> {
  const channel = new Channel<SearchEvent>();
  channel.onmessage = onEvent;
  return invoke<number>("search_vault", { query, options, onEvent: channel });
}

/** Cancel search `id` if it is still the active one; unknown ids are ignored by Rust. */
export function cancelSearch(id: number): Promise<void> {
  return invoke<void>("search_cancel", { id });
}
