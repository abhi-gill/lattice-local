<script lang="ts">
  // Properties (frontmatter) panel above the editor (EDIT-03). Every edit is an ordinary CM6
  // transaction built by ops.ts (range splice), so undo and autosave behave like typing.
  import { onMount } from "svelte";
  import type { EditorView } from "@codemirror/view";
  import { parseProperties } from "./locate";
  import { addProperty, deleteProperty, setProperty } from "./ops";
  import type { ParsedProperties, PropertyEntry, PropertyValue } from "./types";

  const COLLAPSED_KEY = "ui:properties-collapsed";

  interface KV {
    get(key: string): Promise<string | null>;
    set(key: string, value: string): Promise<void>;
  }
  let { view, tick, kv }: { view: EditorView | null; tick: number; kv?: KV } = $props();

  const parsed = $derived.by((): ParsedProperties => {
    void tick;
    return view ? parseProperties(view.state) : { status: "none" };
  });
  const readOnly = $derived.by(() => {
    void tick;
    return !view || view.state.readOnly;
  });
  const disabled = $derived(readOnly || parsed.status === "invalid");

  let collapsed = $state(false);
  let newKey = $state("");
  let newType = $state<"text" | "number" | "checkbox" | "list">("text");

  onMount(() => {
    void kv
      ?.get(COLLAPSED_KEY)
      .then((v) => {
        if (v === "1") collapsed = true;
      })
      .catch(() => undefined);
  });

  function toggle() {
    collapsed = !collapsed;
    void kv?.set(COLLAPSED_KEY, collapsed ? "1" : "0").catch(() => undefined);
  }

  function apply(spec: ReturnType<typeof setProperty>) {
    if (!view || !spec) return;
    view.dispatch({ changes: spec, userEvent: "input.properties" });
  }

  const set = (key: string, v: PropertyValue) => view && apply(setProperty(view.state, key, v));

  function textOf(e: PropertyEntry): string {
    if (e.kind === "string") return String(e.value ?? "");
    return e.raw;
  }

  function commitText(e: PropertyEntry, el: HTMLInputElement) {
    if (el.value === textOf(e)) return;
    set(e.key, el.value);
  }

  function commitNumber(e: PropertyEntry, el: HTMLInputElement) {
    const n = Number(el.value);
    if (el.value.trim() === "" || !Number.isFinite(n) || n === e.value) return;
    set(e.key, n);
  }

  function listOf(e: PropertyEntry): PropertyValue[] {
    return Array.isArray(e.value) ? (e.value as PropertyValue[]) : [];
  }

  function addChip(e: PropertyEntry, el: HTMLInputElement) {
    let v = el.value.trim();
    if (e.key === "tags" || e.key === "tag") v = v.replace(/^#+/, "");
    if (!v) return;
    el.value = "";
    set(e.key, [...listOf(e), v]);
  }

  function removeChip(e: PropertyEntry, i: number) {
    set(e.key, listOf(e).filter((_, j) => j !== i));
  }

  function remove(e: PropertyEntry) {
    if (view) apply(deleteProperty(view.state, e.key));
  }

  const exists = $derived(parsed.status === "ok" && parsed.entries.some((e) => e.key === newKey.trim()));

  function add() {
    const key = newKey.trim();
    if (!view || !key || exists) return;
    const v: PropertyValue = newType === "number" ? 0 : newType === "checkbox" ? false : newType === "list" ? [] : "";
    apply(addProperty(view.state, key, v));
    newKey = "";
  }

  function editAsSource() {
    if (!view) return;
    view.dispatch({ selection: { anchor: 0 }, scrollIntoView: true });
    view.focus();
  }

  function onEnter(ev: KeyboardEvent, fn: () => void) {
    if (ev.key === "Enter") {
      ev.preventDefault();
      fn();
    }
  }
</script>

<section class="lattice-properties" data-testid="properties-panel">
  <button
    type="button"
    class="lattice-properties-toggle"
    data-testid="properties-toggle"
    aria-expanded={!collapsed}
    onclick={toggle}>{collapsed ? "Show properties" : "Properties"}</button>
  {#if !collapsed}
    {#if parsed.status === "invalid"}
      <div class="lattice-properties-error" data-testid="properties-error" role="status">
        <span class="lattice-chip error">Invalid YAML: {parsed.error}</span>
        <button type="button" data-testid="properties-edit-source" onclick={editAsSource}>Edit as source</button>
      </div>
    {/if}
    {#if parsed.status === "ok"}
      <ul class="lattice-properties-rows">
        {#each parsed.entries as e (e.key)}
          <li class="lattice-property" data-testid="property-row" data-key={e.key}>
            <span class="lattice-property-key">{e.key}</span>
            {#if e.kind === "boolean"}
              <input
                type="checkbox"
                aria-label={e.key}
                checked={e.value === true}
                {disabled}
                onchange={(ev) => set(e.key, ev.currentTarget.checked)} />
            {:else if e.kind === "number"}
              <input
                type="number"
                aria-label={e.key}
                value={String(e.value)}
                {disabled}
                onblur={(ev) => commitNumber(e, ev.currentTarget)}
                onkeydown={(ev) => onEnter(ev, () => commitNumber(e, ev.currentTarget))} />
            {:else if e.kind === "list"}
              <span class="lattice-chips">
                {#each listOf(e) as item, i (i)}
                  <span class="lattice-chip">
                    {String(item)}
                    <button
                      type="button"
                      aria-label={`Remove ${String(item)}`}
                      {disabled}
                      onclick={() => removeChip(e, i)}>x</button>
                  </span>
                {/each}
                <input
                  type="text"
                  class="lattice-chip-input"
                  aria-label={`Add to ${e.key}`}
                  placeholder="Add"
                  {disabled}
                  onkeydown={(ev) => onEnter(ev, () => addChip(e, ev.currentTarget))} />
              </span>
            {:else if e.kind === "object"}
              <input type="text" aria-label={e.key} value={e.raw} disabled title="Edit as source" />
            {:else}
              <input
                type="text"
                aria-label={e.key}
                value={textOf(e)}
                {disabled}
                onblur={(ev) => commitText(e, ev.currentTarget)}
                onkeydown={(ev) => onEnter(ev, () => commitText(e, ev.currentTarget))} />
            {/if}
            <button
              type="button"
              class="lattice-property-delete"
              aria-label={`Delete ${e.key}`}
              {disabled}
              onclick={() => remove(e)}>Delete</button>
          </li>
        {/each}
      </ul>
    {/if}
    <div class="lattice-property-add">
      <input
        type="text"
        aria-label="New property name"
        data-testid="property-new-key"
        placeholder="Property name"
        {disabled}
        bind:value={newKey}
        onkeydown={(ev) => onEnter(ev, add)} />
      <select aria-label="New property type" data-testid="property-new-type" {disabled} bind:value={newType}>
        <option value="text">Text</option>
        <option value="number">Number</option>
        <option value="checkbox">Checkbox</option>
        <option value="list">List</option>
      </select>
      <button type="button" data-testid="property-add" disabled={disabled || !newKey.trim() || exists} onclick={add}>
        Add property
      </button>
    </div>
  {/if}
</section>
