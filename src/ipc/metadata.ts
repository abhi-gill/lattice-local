import { Channel, invoke } from "@tauri-apps/api/core";
import type { IndexChunk } from "./types";

/**
 * Stream the full index from Rust. Bulk data travels over a Channel (never an event); the promise resolves
 * once the terminal `done` chunk has been delivered to `onChunk`. Rejects if the command fails.
 */
export async function indexSnapshot(onChunk: (chunk: IndexChunk) => void): Promise<void> {
  const channel = new Channel<IndexChunk>();
  let finish!: () => void;
  const done = new Promise<void>((resolve) => {
    finish = resolve;
  });
  channel.onmessage = (chunk) => {
    onChunk(chunk);
    if (chunk.kind === "done") finish();
  };
  await invoke<void>("index_snapshot", { onEvent: channel });
  await done;
}
