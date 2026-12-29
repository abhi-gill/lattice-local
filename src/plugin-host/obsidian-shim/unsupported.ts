// Loud-fail primitives for the obsidian shim (PLGN-05 success criterion 1, Pitfall 3, D-01).
//
// A documented-but-unimplemented `obsidian` member must FAIL LOUDLY (throw) rather than
// return `undefined`: silent partial support is the forbidden failure mode. These primitives
// are the throwing substrate; `hit-log.ts` records each occurrence and `index.ts` wires them
// into the `obsidian` module Proxy.

/** The pinned target Obsidian API version (D-13). Everything the shim reports speaks this. */
export const TARGET_API = "1.14.4" as const;

/** Thrown when a documented obsidian member exists in the pinned typings but Lattice does not implement it. */
export class UnsupportedApiError extends Error {
  /** The obsidian member name (or module specifier) that was touched. */
  readonly member: string;

  constructor(member: string, message?: string) {
    super(message ?? `obsidian.${member} is not supported by Lattice (target API ${TARGET_API}).`);
    this.name = "UnsupportedApiError";
    this.member = member;
    // Keep the prototype chain correct when targeting ES2022 class output.
    Object.setPrototypeOf(this, UnsupportedApiError.prototype);
  }
}

/**
 * A loud stub for a documented-but-unimplemented obsidian export.
 *
 * Returns a callable/newable Proxy: invoking it (`member(...)`) or `new member(...)` throws
 * `UnsupportedApiError` and first calls `onHit()` so the compat hit log records the use. Plain
 * property reads on the stub (feature-detection) are left to default behaviour and do NOT throw,
 * so `typeof obsidian.X === "function"` stays truthy while actually *using* X fails loudly.
 */
export function unsupportedClass(name: string, onHit: () => void): unknown {
  const target = function unsupportedStub(): never {
    throw new UnsupportedApiError(name);
  } as unknown as object;

  const thrower = (): never => {
    onHit();
    throw new UnsupportedApiError(name);
  };

  return new Proxy(target, {
    apply: thrower,
    construct: thrower,
  });
}
