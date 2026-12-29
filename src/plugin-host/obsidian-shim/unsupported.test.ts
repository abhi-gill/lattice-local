import { beforeEach, describe, expect, it, vi } from "vitest";
import { HitLog } from "./hit-log";
import { obsidianModule, register } from "./index";
import { TARGET_API, UnsupportedApiError } from "./unsupported";

describe("UnsupportedApiError", () => {
  it("formats the documented message against the pinned target API", () => {
    const err = new UnsupportedApiError("htmlToMarkdown");
    expect(err).toBeInstanceOf(Error);
    expect(err.message).toBe(`obsidian.htmlToMarkdown is not supported by Lattice (target API ${TARGET_API}).`);
    expect(err.member).toBe("htmlToMarkdown");
  });
});

describe("loud-fail obsidian module Proxy", () => {
  let log: HitLog;

  beforeEach(() => {
    log = new HitLog();
  });

  it("throws UnsupportedApiError and records a hit when a documented-but-unimplemented export is CALLED", () => {
    const mod = obsidianModule("unsupported-api", log) as { htmlToMarkdown: (s: string) => string };
    // `htmlToMarkdown` is in obsidian.d.ts but Lattice does not implement it (05-RESEARCH).
    expect(() => mod.htmlToMarkdown("<p>hello</p>")).toThrow(UnsupportedApiError);

    const hits = log.hits();
    expect(hits).toHaveLength(1);
    expect(hits[0]).toMatchObject({ pluginId: "unsupported-api", member: "htmlToMarkdown", kind: "unsupported" });
  });

  it("returns undefined (never throws) for an UNKNOWN member and records it as 'unknown'", () => {
    const mod = obsidianModule("probe", log) as Record<string, unknown>;
    expect(mod.someMemberNotInTheDts).toBeUndefined();

    const hits = log.hits();
    expect(hits).toHaveLength(1);
    expect(hits[0]).toMatchObject({ member: "someMemberNotInTheDts", kind: "unknown" });
  });

  it("does NOT record a hit on mere property READ of a documented member (feature-detection stays quiet)", () => {
    const mod = obsidianModule("probe", log) as Record<string, unknown>;
    // Reading the stub (e.g. destructuring) must not fire — only using it does.
    const fn = mod.htmlToMarkdown;
    expect(fn).toBeTypeOf("function");
    expect(log.hits()).toHaveLength(0);
  });

  it("surfaces a Notice only once per member per session (dedupes)", () => {
    const notifier = vi.fn();
    log.setNotifier(notifier);
    const mod = obsidianModule("unsupported-api", log) as { htmlToMarkdown: (s: string) => string };

    expect(() => mod.htmlToMarkdown("a")).toThrow();
    expect(() => mod.htmlToMarkdown("b")).toThrow();

    expect(log.hits()).toHaveLength(2); // every use is recorded
    expect(notifier).toHaveBeenCalledTimes(1); // but the user is notified once per member
  });

  it("returns a REGISTERED implemented member verbatim (later facade plans call register())", () => {
    const impl = { marker: "real-impl" };
    register("Platform", impl);
    const mod = obsidianModule("probe", log) as { Platform: typeof impl };
    expect(mod.Platform).toBe(impl);
    expect(log.hits()).toHaveLength(0);
  });
});
