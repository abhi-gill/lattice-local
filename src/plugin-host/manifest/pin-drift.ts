// Pin-drift typecheck (Pitfall 10 — moving API target; PLGN-05 VALIDATION "typings drift" Wave 0).
//
// The shim is built against the pinned `obsidian@1.14.4` typings (types-only devDependency, D-13/
// D-14). This file is a COMPILE-TIME assertion that the shim's implemented members stay assignable to
// the pinned obsidian API surface. It ships nothing and runs nothing — it exists so that `pnpm check`
// (svelte-check) FAILS when the `obsidian` pin is bumped AND a member's shape changed (renamed,
// removed, or an incompatible signature). That is the mechanical guard D-12/Pitfall 10 require: a
// future re-pin cannot silently drift the shim away from the API it claims to implement.
//
// `satisfies Pick<typeof import("obsidian"), ...>` is the check:
//   - if the pin REMOVES/RENAMES a member, the `Pick<...>` key is an error;
//   - if the pin CHANGES a member's signature incompatibly, the value assignment fails `satisfies`.
// It deliberately covers the stable utility surface (clean function/value signatures); classes carry
// partial shim implementations and are conformance-checked at their own definition sites.
import {
  apiVersion,
  debounce,
  getLanguage,
  normalizePath,
  parseYaml,
  prepareFuzzySearch,
  requireApiVersion,
  setTooltip,
  stringifyYaml,
} from "../obsidian-shim/misc";
import { addIcon, getIcon, getIconIds, setIcon } from "../obsidian-shim/ui/icons";

/**
 * The pinned-API conformance guard. Each entry pins a shim implementation to the pinned
 * `obsidian@1.14.4` typing of the same name; `satisfies Pick<...>` fails `pnpm check` on pin drift.
 */
export const PIN_DRIFT_GUARD = {
  apiVersion,
  normalizePath,
  requireApiVersion,
  parseYaml,
  stringifyYaml,
  getLanguage,
  setTooltip,
  debounce,
  prepareFuzzySearch,
  getIcon,
  getIconIds,
  setIcon,
  addIcon,
} satisfies Pick<
  typeof import("obsidian"),
  | "apiVersion"
  | "normalizePath"
  | "requireApiVersion"
  | "parseYaml"
  | "stringifyYaml"
  | "getLanguage"
  | "setTooltip"
  | "debounce"
  | "prepareFuzzySearch"
  | "getIcon"
  | "getIconIds"
  | "setIcon"
  | "addIcon"
>;
