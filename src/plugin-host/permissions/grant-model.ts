// TS grant model — a UX-only mirror of the Rust grant evaluator (D-05: deny > allow, unknown = deny).
//
// This exists so the Settings > Plugins panel can PRE-CHECK a grant change (decide whether a toggle
// is a widening that needs the native confirmation, and render honest consent copy) WITHOUT ever
// being the authority. The authoritative decision is always Rust: the webview re-reads grants after
// every `plugin_grants_set` and shows only what Rust returned (05-RESEARCH "Grant model": enforce on
// BOTH sides, TS is UX; "Sandbox and dual gate (honest model)"). Resources are opaque strings on the
// wire — this module only knows how to RENDER and PRE-CHECK the curated set.
import type { Grants } from "../../ipc/plugins";

/** The grant resources the UI can toggle (05-RESEARCH "Grant model"). Opaque to Rust; labelled here. */
export const GRANT_RESOURCES = ["fs.vault", "fs.adapter", "net.hosts", "exec.git", "clipboard", "open_external"] as const;
export type GrantResource = (typeof GRANT_RESOURCES)[number];

export type GrantDecision = "allow" | "deny";

export interface GrantMeta {
  resource: GrantResource;
  /** Short human label for the toggle + granted-scope display. */
  label: string;
  /** What a WELL-BEHAVED plugin is EXPECTED to do with this grant (honest: the grant limits the
   *  expected effect, not what hostile in-realm code could do — D-01). */
  expected: string;
  /** True when the capability is itself arbitrary code execution that no in-realm limit contains
   *  (exec.git: repo-local .git/config + hooks run programs — D-08). Drives the consent disclosure. */
  arbitraryCode: boolean;
}

export const GRANT_META: Readonly<Record<GrantResource, GrantMeta>> = Object.freeze({
  "fs.vault": {
    resource: "fs.vault",
    label: "Vault files",
    expected: "Read and write note files in your vault through the Vault API.",
    arbitraryCode: false,
  },
  "fs.adapter": {
    resource: "fs.adapter",
    label: "Raw vault paths",
    expected: "Read and write raw files under the vault (its own plugin folder is always allowed).",
    arbitraryCode: false,
  },
  "net.hosts": {
    resource: "net.hosts",
    label: "Network hosts",
    expected: "Make network requests to an allow-list of hosts, brokered and SSRF-checked in Rust.",
    arbitraryCode: false,
  },
  "exec.git": {
    resource: "exec.git",
    label: "Run git",
    expected: "Run the system git binary to stage, commit, pull and push.",
    arbitraryCode: true,
  },
  clipboard: {
    resource: "clipboard",
    label: "Clipboard",
    expected: "Read from and write to the system clipboard.",
    arbitraryCode: false,
  },
  open_external: {
    resource: "open_external",
    label: "Open external links",
    expected: "Open URLs and files in your default apps.",
    arbitraryCode: false,
  },
});

export function isGrantResource(resource: string): resource is GrantResource {
  return (GRANT_RESOURCES as readonly string[]).includes(resource);
}

/** Rust-mirroring evaluator for UX pre-check ONLY: deny beats allow; anything not in allow denies. */
export function evaluate(grants: Grants, resource: string): GrantDecision {
  if (grants.deny.includes(resource)) return "deny"; // deny > allow (D-05)
  if (grants.allow.includes(resource)) return "allow";
  return "deny"; // unknown / unlisted = deny (D-05)
}

export function isAllowed(grants: Grants, resource: string): boolean {
  return evaluate(grants, resource) === "allow";
}

/** The next grant table after toggling one resource (UX INTENT only; Rust persists authoritatively). */
export function withGrant(grants: Grants, resource: GrantResource, on: boolean): Grants {
  const allow = new Set(grants.allow);
  const deny = new Set(grants.deny);
  if (on) {
    allow.add(resource);
    deny.delete(resource); // clearing a deny is itself an enabling change
  } else {
    allow.delete(resource); // removing the allow revokes it (falls back to default-deny)
    deny.delete(resource);
  }
  return { allow: [...allow], deny: [...deny] };
}

/** A change is a WIDENING (so it requires the native confirmation, D-06) if any known resource goes
 *  deny -> allow between the two tables. Narrowing / revoking is never a widening. */
export function isWidening(before: Grants, after: Grants): boolean {
  return GRANT_RESOURCES.some((r) => evaluate(before, r) === "deny" && evaluate(after, r) === "allow");
}

/** The known resources currently held (evaluate = allow), in canonical order, for the granted display. */
export function grantedResources(grants: Grants): GrantResource[] {
  return GRANT_RESOURCES.filter((r) => isAllowed(grants, r));
}
