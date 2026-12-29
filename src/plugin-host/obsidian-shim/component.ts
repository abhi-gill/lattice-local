// Component — the unload / kill substrate (Pattern 4, PLGN-07).
//
// Every disposable effect a plugin creates is funnelled through a Component's disposer stack, so
// `unload()` can reverse EVERYTHING the plugin did, LIFO, and recurse into child components. The
// full kill-switch (05-19) is built on top of this: if `unload()` reverses all registrations, a
// misbehaving plugin can be torn down cleanly (the only thing it cannot undo is a synchronous
// infinite loop, which needs the hard webview-reload kill — out of scope here).
//
// Implemented exactly per the pinned obsidian typings: load/unload/onload/onunload/addChild/
// removeChild/register/registerEvent/registerDomEvent/registerInterval.
import type { EventRef } from "obsidian";

/**
 * Symbol carrying an EventRef's detach closure. Our Events facade (a later plan) sets
 * `(ref as Record<PropertyKey, unknown>)[EVENT_DETACH] = () => emitter.offref(ref)` so
 * `registerEvent` can reverse the subscription on unload without knowing the emitter.
 */
export const EVENT_DETACH = Symbol("lattice.eventDetach");

type AnyEl = Window | Document | HTMLElement;

export class Component {
  /** Obsidian exposes `_loaded`; the loader sets it true around the awaited `onload()`. */
  _loaded = false;

  private readonly _children = new Set<Component>();
  private readonly _disposers: Array<() => void> = [];

  /** Load this component and its children. */
  load(): void {
    if (this._loaded) return;
    this._loaded = true;
    this.onload();
    for (const child of this._children) child.load();
  }

  /** Override to load your component. */
  onload(): void {}

  /** Unload this component and its children: children first, then disposers LIFO, then onunload. */
  unload(): void {
    if (!this._loaded) return;
    this._loaded = false;
    for (const child of [...this._children]) this.removeChild(child);
    while (this._disposers.length > 0) {
      const dispose = this._disposers.pop();
      try {
        dispose?.();
      } catch {
        // A faulty disposer must not block the rest of teardown (PLGN-07).
      }
    }
    this.onunload();
  }

  /** Override to unload your component. */
  onunload(): void {}

  /** Add a child component, loading it if this component is loaded. */
  addChild<T extends Component>(component: T): T {
    this._children.add(component);
    if (this._loaded) component.load();
    return component;
  }

  /** Remove a child component, unloading it. */
  removeChild<T extends Component>(component: T): T {
    if (this._children.delete(component)) component.unload();
    return component;
  }

  /** Register a callback to be called when unloading. */
  register(cb: () => unknown): void {
    this._disposers.push(cb);
  }

  /** Register an event to be detached when unloading. */
  registerEvent(eventRef: EventRef): void {
    this.register(() => {
      const detach = (eventRef as Record<PropertyKey, unknown>)?.[EVENT_DETACH];
      if (typeof detach === "function") (detach as () => void)();
    });
  }

  /** Register a DOM event to be detached when unloading. */
  registerDomEvent<K extends string>(
    el: AnyEl,
    type: K,
    callback: (this: HTMLElement, ev: Event) => unknown,
    options?: boolean | AddEventListenerOptions,
  ): void {
    el.addEventListener(type, callback as EventListener, options);
    this.register(() => el.removeEventListener(type, callback as EventListener, options));
  }

  /** Register an interval (from window.setInterval) to be cancelled when unloading. */
  registerInterval(id: number): number {
    this.register(() => clearInterval(id));
    return id;
  }
}
