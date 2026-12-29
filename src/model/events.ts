// Minimal Obsidian-shaped event emitter (Events.on/off/offref/trigger/tryTrigger).
/* eslint-disable @typescript-eslint/no-explicit-any */
export type EventCallback = (...args: any[]) => unknown;

export interface EventRef {
  e: Events;
  name: string;
  fn: EventCallback;
  ctx?: unknown;
}

export class Events {
  private handlers = new Map<string, EventRef[]>();

  on(name: string, fn: EventCallback, ctx?: unknown): EventRef {
    const ref: EventRef = { e: this, name, fn, ctx };
    const list = this.handlers.get(name) ?? [];
    list.push(ref);
    this.handlers.set(name, list);
    return ref;
  }

  off(name: string, fn: EventCallback): void {
    const list = this.handlers.get(name);
    if (!list) return;
    this.handlers.set(
      name,
      list.filter((r) => r.fn !== fn),
    );
  }

  offref(ref: EventRef): void {
    const list = this.handlers.get(ref.name);
    if (!list) return;
    this.handlers.set(
      ref.name,
      list.filter((r) => r !== ref),
    );
  }

  /** Number of live listeners for an event (lets UI-level commands report availability). */
  listenerCount(name: string): number {
    return this.handlers.get(name)?.length ?? 0;
  }

  trigger(name: string, ...args: unknown[]): void {
    for (const ref of [...(this.handlers.get(name) ?? [])]) {
      ref.fn.apply(ref.ctx, args);
    }
  }

  /** Like trigger, but one throwing listener never blocks the others. */
  tryTrigger(ref: EventRef, args: unknown[]): void {
    try {
      ref.fn.apply(ref.ctx, args);
    } catch (e) {
      console.error(e);
    }
  }

  /** Trigger isolating listener exceptions. */
  triggerSafe(name: string, ...args: unknown[]): void {
    for (const ref of [...(this.handlers.get(name) ?? [])]) this.tryTrigger(ref, args);
  }
}
