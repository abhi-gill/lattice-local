// Svelte reactivity bridge (Pitfall 6): model objects stay plain; components read a version
// counter that bumps on any named event, and re-derive from the model.
import type { Events, EventRef } from "./events";

export interface Version {
  readonly current: number;
  dispose(): void;
}

export function useVersion(emitter: Events, names: string[]): Version {
  let current = $state(0);
  const refs: EventRef[] = names.map((n) =>
    emitter.on(n, () => {
      current += 1;
    }),
  );
  return {
    get current() {
      return current;
    },
    dispose() {
      for (const r of refs) emitter.offref(r);
    },
  };
}
