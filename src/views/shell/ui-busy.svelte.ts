// Shared "something the user is waiting on is loading" flag for the header eye. Each view reports
// under its own key; the eye spins while any key is busy. (The Dock icon is driven separately, from
// Rust busy guards around the same operations.)
const keys = $state<Record<string, boolean>>({});

export const uiBusy = {
  set(key: string, busy: boolean): void {
    if (busy) keys[key] = true;
    else delete keys[key];
  },
  get any(): boolean {
    return Object.keys(keys).length > 0;
  },
};
