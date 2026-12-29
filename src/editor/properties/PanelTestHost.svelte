<script lang="ts">
  // Test-only wrapper that owns the reactive `tick` the production MarkdownView bumps on docChanged.
  import type { EditorView } from "@codemirror/view";
  import PropertiesPanel from "./PropertiesPanel.svelte";
  let { view, kv }: { view: EditorView; kv?: { get(k: string): Promise<string | null>; set(k: string, v: string): Promise<void> } } = $props();
  let tick = $state(0);
  export function bump() {
    tick++;
  }
</script>

<PropertiesPanel {view} {tick} {kv} />
