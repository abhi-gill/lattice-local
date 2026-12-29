// UX-side grant model: a mirror of the Rust grant evaluator (deny > allow, unknown = deny — D-05)
// used ONLY for the consent UX pre-check. The authoritative decision is always Rust (05-RESEARCH
// "Grant model": enforce on BOTH sides, TS is UX).
import { describe, it, expect } from "vitest";
import type { Grants } from "../../ipc/plugins";
import {
  GRANT_META,
  GRANT_RESOURCES,
  evaluate,
  grantedResources,
  isAllowed,
  isWidening,
  withGrant,
} from "./grant-model";

const g = (allow: string[] = [], deny: string[] = []): Grants => ({ allow, deny });

describe("grant-model evaluate (deny > allow, unknown = deny)", () => {
  it("deny beats allow for the same resource (deny > allow, D-05)", () => {
    expect(evaluate(g(["exec.git"], ["exec.git"]), "exec.git")).toBe("deny");
  });

  it("an unlisted resource denies by default", () => {
    expect(evaluate(g(), "fs.vault")).toBe("deny");
    expect(evaluate(g(["fs.vault"]), "net.hosts")).toBe("deny");
  });

  it("a resource present only in allow is allowed", () => {
    expect(evaluate(g(["fs.vault"]), "fs.vault")).toBe("allow");
    expect(isAllowed(g(["fs.vault"]), "fs.vault")).toBe(true);
    expect(isAllowed(g([], ["fs.vault"]), "fs.vault")).toBe(false);
  });
});

describe("grant-model withGrant / isWidening", () => {
  it("turning a grant ON adds it to allow and clears any deny", () => {
    expect(withGrant(g([], ["exec.git"]), "exec.git", true)).toEqual({ allow: ["exec.git"], deny: [] });
  });

  it("turning a grant OFF removes the allow so it falls back to default-deny (revoke)", () => {
    expect(evaluate(withGrant(g(["fs.vault"]), "fs.vault", false), "fs.vault")).toBe("deny");
  });

  it("widening (deny -> allow) is detected; revoking is not a widening", () => {
    const before = g(["fs.vault"]);
    expect(isWidening(before, withGrant(before, "exec.git", true))).toBe(true); // adds a new allow
    expect(isWidening(before, withGrant(before, "fs.vault", false))).toBe(false); // revoke
    // clearing a deny is still a widening (it enables a previously-forbidden resource)
    expect(isWidening(g([], ["net.hosts"]), withGrant(g([], ["net.hosts"]), "net.hosts", true))).toBe(true);
  });
});

describe("grant-model metadata", () => {
  it("every known resource has metadata; only exec.git is flagged arbitrary-code (D-08)", () => {
    for (const r of GRANT_RESOURCES) expect(GRANT_META[r]).toBeTruthy();
    expect(GRANT_META["exec.git"].arbitraryCode).toBe(true);
    expect(GRANT_META["fs.vault"].arbitraryCode).toBe(false);
    expect(GRANT_META["net.hosts"].arbitraryCode).toBe(false);
  });

  it("grantedResources lists only the allowed known resources, in canonical order", () => {
    expect(grantedResources(g(["exec.git", "fs.vault"], []))).toEqual(["fs.vault", "exec.git"]);
    expect(grantedResources(g(["fs.vault"], ["fs.vault"]))).toEqual([]); // deny wins
  });
});
