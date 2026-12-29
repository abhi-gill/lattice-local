// Misc obsidian utilities (PLGN-05, D-13). Platform flags, path/format helpers, fuzzy search and
// the lazy `moment` binding — the non-UI surface the four curated plugins touch.
//
// KEY CONSTRAINTS:
//  - `prepareFuzzySearch` reuses `fuzzysort` 4.0.2 — the SAME engine as the app quick switcher —
//    so plugin fuzzy ranking matches the app (05-RESEARCH "Don't Hand-Roll").
//  - `moment` (4.5 MB) is NEVER statically imported here; it is pulled via a dynamic `import()` only
//    when first touched / preloaded, so it is code-split OUT of the main chunk (T-05-13-2).
//  - `Platform` reports `isDesktopApp:true`, `isMobile/isMobileApp:false`, `isMacOS`/`isWin` per OS
//    (D-13) — `isDesktopApp:true` is what obsidian-git's `useSimpleGit` branch requires.
//  - `parseYaml`/`stringifyYaml` go through the existing `yaml` engine (Phase 1 L-02).
import * as fuzzysort from "fuzzysort";
import { parse as yamlParse, stringify as yamlStringify } from "yaml";
import type { Debouncer, SearchResult, TooltipOptions } from "obsidian";
import { register } from "./index";
import { TARGET_API, UnsupportedApiError } from "./unsupported";

// ─── Platform (D-13) ────────────────────────────────────────────────────────────────────────────

function detectOS(): { isMacOS: boolean; isWin: boolean; isLinux: boolean; isSafari: boolean } {
  const nav = typeof navigator !== "undefined" ? navigator : undefined;
  const probe = `${nav?.platform ?? ""} ${nav?.userAgent ?? ""}`;
  const ua = nav?.userAgent ?? "";
  const isMacOS = /Mac|iPhone|iPad|iPod/i.test(probe);
  const isWin = !isMacOS && /Win/i.test(probe);
  const isLinux = !isMacOS && !isWin;
  const isSafari = /^((?!chrome|android|chromium).)*safari/i.test(ua);
  return { isMacOS, isWin, isLinux, isSafari };
}

const os = detectOS();

/** Obsidian `Platform` (D-13). Lattice is always the desktop app, never mobile. */
export const Platform = {
  isDesktop: true,
  isMobile: false,
  isDesktopApp: true,
  isMobileApp: false,
  isIosApp: false,
  isAndroidApp: false,
  isPhone: false,
  isTablet: false,
  isMacOS: os.isMacOS,
  isWin: os.isWin,
  isLinux: os.isLinux,
  isSafari: os.isSafari,
  resourcePathPrefix: "app://local/",
} as const;

// ─── Version ──────────────────────────────────────────────────────────────────────────────────

/** The API version Lattice reports (D-13). */
export const apiVersion = TARGET_API as string;

function compareVersions(a: string, b: string): number {
  const pa = a.split(".").map((n) => Number.parseInt(n, 10) || 0);
  const pb = b.split(".").map((n) => Number.parseInt(n, 10) || 0);
  for (let i = 0; i < Math.max(pa.length, pb.length); i++) {
    const diff = (pa[i] ?? 0) - (pb[i] ?? 0);
    if (diff !== 0) return diff > 0 ? 1 : -1;
  }
  return 0;
}

/** True when Lattice's reported API version is at least `version` (D-13). */
export function requireApiVersion(version: string): boolean {
  return compareVersions(apiVersion, version) >= 0;
}

// ─── Path / format helpers ──────────────────────────────────────────────────────────────────────

/** Normalize a vault-relative path: forward slashes, collapsed + trimmed, NFC, nbsp -> space. */
export function normalizePath(path: string): string {
  const p = path
    .replace(/[  ]/g, " ")
    .replace(/\\/g, "/")
    .replace(/\/{2,}/g, "/")
    .replace(/(^\/+|\/+$)/g, "")
    .normalize("NFC");
  return p === "" ? "/" : p;
}

/** Parse YAML through the lossless `yaml` engine (Phase 1 L-02). */
export function parseYaml(yaml: string): unknown {
  return yamlParse(yaml);
}

/** Serialize an object to YAML through the `yaml` engine. */
export function stringifyYaml(obj: unknown): string {
  return yamlStringify(obj);
}

/** The display language (e.g. "en"), from the host navigator. */
export function getLanguage(): string {
  const lang = typeof navigator !== "undefined" ? navigator.language : undefined;
  return lang ? lang.split("-")[0] : "en";
}

/** Set an accessible tooltip on an element (aria-label + data-tooltip; no HTML sink). */
export function setTooltip(el: HTMLElement, tooltip: string, options?: TooltipOptions): void {
  void options;
  el.setAttribute("aria-label", tooltip);
  el.setAttribute("data-tooltip", tooltip);
}

/** Obsidian `debounce`: coalesce calls, firing the trailing one after `timeout` ms. */
export function debounce<T extends unknown[], V>(cb: (...args: [...T]) => V, timeout = 0, resetTimer = false): Debouncer<T, V> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  let pending: T | undefined;

  const fire = (): V | void => {
    timer = undefined;
    const args = pending;
    pending = undefined;
    if (args) return cb(...args);
    return undefined;
  };

  const debounced = function (this: unknown, ...args: T): Debouncer<T, V> {
    pending = args;
    if (resetTimer && timer !== undefined) clearTimeout(timer);
    if (resetTimer || timer === undefined) timer = setTimeout(fire, timeout);
    return debounced;
  } as Debouncer<T, V>;

  debounced.cancel = function (): Debouncer<T, V> {
    if (timer !== undefined) clearTimeout(timer);
    timer = undefined;
    pending = undefined;
    return debounced;
  };

  debounced.run = function (): V | void {
    if (timer === undefined) return undefined;
    clearTimeout(timer);
    return fire();
  };

  return debounced;
}

// ─── Fuzzy search (fuzzysort parity) ──────────────────────────────────────────────────────────────

/** Build an Obsidian-shaped fuzzy search over `fuzzysort` — the app quick-switcher engine. */
export function prepareFuzzySearch(query: string): (text: string) => SearchResult | null {
  const q = query.trim();
  if (q === "") {
    // Empty query: matches everything with a neutral score (Obsidian behaviour).
    return () => ({ score: 0, matches: [] });
  }
  return (text: string): SearchResult | null => {
    const result = fuzzysort.single(q, text);
    if (!result) return null;
    const matches = result.indexes.map((i) => [i, i + 1] as [number, number]).sort((a, b) => a[0] - b[0]);
    return { score: result.score, matches };
  };
}

// ─── moment (lazy — kept out of the main chunk, T-05-13-2) ────────────────────────────────────────

let momentImpl: ((...args: unknown[]) => unknown) | undefined;
let momentLoading: Promise<unknown> | undefined;

/** True once `moment` has been dynamically imported (used by tests + the host). */
export function isMomentLoaded(): boolean {
  return momentImpl !== undefined;
}

/**
 * Dynamically import `moment` ON FIRST USE and register it as the live `moment` member. The host
 * (05-14 convergence) awaits this before activating a moment-using plugin so the binding is ready.
 * The dynamic `import()` is what code-splits moment's 4.5 MB out of the main chunk.
 */
export async function loadMoment(): Promise<unknown> {
  if (momentImpl) return momentImpl;
  if (!momentLoading) {
    momentLoading = import("moment").then((mod) => {
      const impl = ((mod as { default?: unknown }).default ?? mod) as (...args: unknown[]) => unknown;
      momentImpl = impl;
      register("moment", impl); // Replace the lazy proxy with the real module.
      return impl;
    });
  }
  return momentLoading;
}

const MOMENT_PROBES = new Set<PropertyKey>(["then", "catch", "finally"]);

/**
 * The `moment` obsidian member until `loadMoment()` replaces it. Calling it before load throws a
 * loud, directional error (never a silent undefined, D-01); touching a property kicks off the lazy
 * import so a subsequent call succeeds once the host has preloaded.
 */
export const moment = new Proxy(function moment() {} as unknown as (...args: unknown[]) => unknown, {
  apply(_target, _thisArg, args: unknown[]) {
    if (momentImpl) return momentImpl(...args);
    void loadMoment();
    throw new UnsupportedApiError("moment", "obsidian.moment is still loading; the host must await loadMoment() before plugins call moment().");
  },
  get(_target, prop) {
    if (momentImpl) return (momentImpl as unknown as Record<PropertyKey, unknown>)[prop];
    if (typeof prop === "string" && !MOMENT_PROBES.has(prop)) void loadMoment();
    return undefined;
  },
});

// ─── Unsupported (loud) ───────────────────────────────────────────────────────────────────────────

/** Loud-unsupported: HTML->Markdown conversion is not implemented (obsidian-git lands `partial`). */
export function htmlToMarkdown(html: string | HTMLElement | Document | DocumentFragment): never {
  void html;
  throw new UnsupportedApiError("htmlToMarkdown", "obsidian.htmlToMarkdown is not supported by Lattice (target API 1.14.4).");
}

register("Platform", Platform);
register("apiVersion", apiVersion);
register("requireApiVersion", requireApiVersion);
register("normalizePath", normalizePath);
register("parseYaml", parseYaml);
register("stringifyYaml", stringifyYaml);
register("getLanguage", getLanguage);
register("setTooltip", setTooltip);
register("debounce", debounce);
register("prepareFuzzySearch", prepareFuzzySearch);
register("moment", moment);
register("htmlToMarkdown", htmlToMarkdown);
