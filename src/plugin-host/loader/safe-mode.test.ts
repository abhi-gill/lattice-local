// Activation watchdog + global/per-plugin safe mode + the "Disable and reload" hard kill (PLGN-07,
// kill-switch design steps 3-4; D-01). Drives the boot gate through an in-memory KV so no backend is
// needed; the authoritative copy of the same decision is cargo-tested in the plugin-host crate
// (`tests/safe_mode.rs`).
import { describe, expect, it } from "vitest";
import {
  bootBlockReason,
  disableAndReload,
  disabledKey,
  GLOBAL_SAFE_MODE_KEY,
  planPluginBoot,
  type SafeModeDeps,
  shouldLoad,
} from "./safe-mode";
import { activatingKey, runUnderWatchdog } from "./watchdog";

const flush = (): Promise<void> => new Promise((r) => setTimeout(r, 0));

/** An in-memory stand-in for the Rust-held app-data KV. */
function memStore(): { map: Map<string, string> } & Required<Pick<SafeModeDeps, "getState" | "setState">> {
  const map = new Map<string, string>();
  return {
    map,
    getState: async (k) => map.get(k) ?? null,
    setState: async (k, v) => {
      map.set(k, v);
    },
  };
}

describe("activation watchdog (PLGN-07 step 3)", () => {
  it("marks before onload and clears only after onLayoutReady on a clean load", async () => {
    const s = memStore();
    const layoutCbs: Array<() => void> = [];
    const onLayoutReady = (cb: () => void): void => {
      layoutCbs.push(cb);
    };

    let markerDuringLoad: string | null = null;
    const activate = async (): Promise<string> => {
      markerDuringLoad = s.map.get(activatingKey("p")) ?? null;
      return "ok";
    };

    const result = await runUnderWatchdog("p", activate, onLayoutReady, s);
    expect(result).toBe("ok");
    // The marker was persisted BEFORE onload ran.
    expect(markerDuringLoad).toBe("true");
    // ...and is NOT cleared until the layout is ready.
    expect(s.map.get(activatingKey("p"))).toBe("true");

    layoutCbs.forEach((cb) => cb());
    await flush();
    expect(s.map.get(activatingKey("p"))).toBe("false");
  });

  it("leaves the marker set when load never completes (crash/hang proxy)", async () => {
    const s = memStore();
    const onLayoutReady = (): void => {};
    await expect(
      runUnderWatchdog(
        "p",
        async () => {
          throw new Error("renderer died mid-onload");
        },
        onLayoutReady,
        s,
      ),
    ).rejects.toThrow(/mid-onload/);
    // A load that never reached onLayoutReady leaves the marker -> next launch starts in safe mode.
    expect(s.map.get(activatingKey("p"))).toBe("true");
  });
});

describe("boot gate: safe mode + crash recovery (PLGN-07 step 4)", () => {
  it("a stale activation marker starts that plugin disabled, with a user notice, and makes it durable", async () => {
    const s = memStore();
    s.map.set(activatingKey("busy"), "true"); // crashed/hung on load last launch

    const decisions = await planPluginBoot(["busy", "healthy"], s);

    const busy = decisions.find((d) => d.id === "busy")!;
    expect(busy.load).toBe(false);
    expect(busy.reason).toBe("crashed-on-load");
    expect(busy.notice).toMatch(/crashed or hung/);
    // Recovery is durable: the plugin is persisted disabled and the stale marker cleared.
    expect(s.map.get(disabledKey("busy"))).toBe("true");
    expect(s.map.get(activatingKey("busy"))).toBe("false");

    const healthy = decisions.find((d) => d.id === "healthy")!;
    expect(healthy.load).toBe(true);
    expect(healthy.reason).toBeNull();
  });

  it("global safe mode holds back every plugin; disabled outranks a marker (mirrors Rust precedence)", async () => {
    const s = memStore();
    s.map.set(disabledKey("a"), "true");
    s.map.set(activatingKey("a"), "true");
    // disabled outranks the marker.
    expect(await bootBlockReason("a", s)).toBe("disabled");

    s.map.set(GLOBAL_SAFE_MODE_KEY, "true");
    // global safe mode outranks everything, for every plugin.
    expect(await bootBlockReason("a", s)).toBe("global-safe-mode");
    expect(await bootBlockReason("b", s)).toBe("global-safe-mode");
    expect(await shouldLoad("b", s)).toBe(false);
  });
});

describe("disable and reload — the hard kill (PLGN-07 step 3)", () => {
  it("persists disabled:true in Rust BEFORE reloading the webview", async () => {
    const s = memStore();
    const order: string[] = [];
    const deps: SafeModeDeps = {
      ...s,
      deactivate: async (id) => {
        order.push("persist");
        s.map.set(disabledKey(id), "true"); // mirrors plugin_deactivate persisting disabled first
      },
      reload: () => order.push("reload"),
    };

    await disableAndReload("busy", deps);

    // Load-bearing ordering: the durable disable happens, THEN the realm is torn down.
    expect(order).toEqual(["persist", "reload"]);
    expect(s.map.get(disabledKey("busy"))).toBe("true");
  });
});
