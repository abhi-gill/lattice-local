import type { FleetState } from "../ipc/fleet";

/**
 * One default `FleetState` for tests (the bridge's cached state, `commands::fleet::FleetState`). Tests override only what they
 * are about, so a field added to `FleetState` is added here once instead of in every test helper.
 */
export function fleetState(over: Partial<FleetState> = {}): FleetState {
  return {
    host: "local",
    mode: "legacy-root",
    attachHost: null,
    settingsWarning: null,
    fleets: [],
    updatedAtMs: 1_794_000_000_000,
    refreshing: false,
    lastError: null,
    ...over,
  };
}
