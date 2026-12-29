<script lang="ts">
  // Health indicator. The label is the only content; colour is decoration.
  import type { Health } from "../../ipc/brain-types";
  import { healthLabel } from "./brain-model";

  let { health, testid = "brain-status" }: { health: Health; testid?: string } = $props();
</script>

<span class="lattice-brain-chip" data-testid={testid} data-health={health}>
  <span class="lattice-brain-dot" aria-hidden="true"></span>{healthLabel(health)}
</span>

<style>
  .lattice-brain-chip {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    font-size: 0.8em;
  }
  .lattice-brain-dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: #888;
  }
  [data-health="connected"] .lattice-brain-dot {
    background: #3a3;
  }
  [data-health="connecting"] .lattice-brain-dot {
    background: #cc3;
  }
  [data-health="authRequired"] .lattice-brain-dot,
  [data-health="offline"] .lattice-brain-dot {
    background: #d93;
  }
  [data-health="error"] .lattice-brain-dot {
    background: #c33;
  }
</style>
