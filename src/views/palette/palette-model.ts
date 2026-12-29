// Pure palette model: ordering, fuzzy filtering (fuzzysort), highlight segments, hotkey hints, windowing.
import * as fuzzysort from "fuzzysort";
import type { Command, CommandRegistry } from "../../app/CommandRegistry";
import { detectPlatform, formatHotkey, type Platform } from "../../app/hotkeys";

export const RECENT_KEY = "ui:recent-commands";
export const MAX_RECENT = 10;
export const VIRTUALIZE_ABOVE = 200;
export const WINDOW_SIZE = 50;

export interface Segment {
  text: string;
  match: boolean;
}

export interface PaletteItem {
  id: string;
  name: string;
  hint: string;
  segments: Segment[];
}

/** Collapse sorted match indexes into alternating segments. Text is returned as data, never as markup. */
export function toSegments(text: string, indexes: readonly number[]): Segment[] {
  if (indexes.length === 0) return [{ text, match: false }];
  const hit = new Set(indexes);
  const out: Segment[] = [];
  for (let i = 0; i < text.length; i++) {
    const match = hit.has(i);
    const last = out[out.length - 1];
    if (last && last.match === match) last.text += text[i];
    else out.push({ text: text[i]!, match });
  }
  return out;
}

export function hintFor(cmd: Command, platform: Platform): string {
  const hk = cmd.hotkeys?.[0];
  return hk ? formatHotkey(hk, platform) : "";
}

export function parseRecent(raw: string | null): string[] {
  if (!raw) return [];
  try {
    const v: unknown = JSON.parse(raw);
    return Array.isArray(v) ? v.filter((x): x is string => typeof x === "string").slice(0, MAX_RECENT) : [];
  } catch {
    return [];
  }
}

/** Most recent first, de-duplicated, capped. */
export function pushRecent(recent: string[], id: string): string[] {
  return [id, ...recent.filter((r) => r !== id)].slice(0, MAX_RECENT);
}

const byName = (a: Command, b: Command) => a.name.localeCompare(b.name);

/** Snapshot of the available commands, prepared once per palette open; `items(query)` is cheap per keystroke. */
export function createPalette(registry: CommandRegistry, recent: string[], platform: Platform = detectPlatform()) {
  const commands = registry.listAvailableCommands();
  const snapshot = fuzzysort.snapshot(commands, { key: "name" });
  const mk = (c: Command, indexes: readonly number[]): PaletteItem => ({
    id: c.id,
    name: c.name,
    hint: hintFor(c, platform),
    segments: toSegments(c.name, indexes),
  });
  return {
    items(query: string): PaletteItem[] {
      const q = query.trim();
      if (q === "") {
        const rank = new Map(recent.slice(0, MAX_RECENT).map((id, i) => [id, i]));
        const recents = commands.filter((c) => rank.has(c.id)).sort((a, b) => rank.get(a.id)! - rank.get(b.id)!);
        const rest = commands.filter((c) => !rank.has(c.id)).sort(byName);
        return [...recents, ...rest].map((c) => mk(c, []));
      }
      return fuzzysort.go(q, snapshot, { limit: 0, threshold: 0 }).map((r) => mk(r.obj, r.indexes));
    },
  };
}

/** Convenience for one-shot use. */
export function paletteItems(registry: CommandRegistry, recent: string[], query: string, platform: Platform = detectPlatform()): PaletteItem[] {
  return createPalette(registry, recent, platform).items(query);
}

/** Render window around the selection once the list is long. */
export function visibleRange(total: number, selected: number): { start: number; end: number } {
  if (total <= VIRTUALIZE_ABOVE) return { start: 0, end: total };
  const start = Math.max(0, Math.min(selected - Math.floor(WINDOW_SIZE / 2), total - WINDOW_SIZE));
  return { start, end: start + WINDOW_SIZE };
}
