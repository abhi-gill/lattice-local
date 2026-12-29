use crate::error::AppError;
use crate::events::{CountMap, IndexFileEntry};
use crate::index_state::{IndexState, Snapshot, SnapshotError, CHUNK_FILES, SNAPSHOT_WAIT};
use serde::Serialize;
use std::collections::BTreeMap;
use tauri::ipc::Channel;
use tauri::State;

/// Wire format of the snapshot stream: `files`* then one `graph` then `done`.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum IndexChunk {
    Files { files: Vec<IndexFileEntry> },
    Graph { resolved: BTreeMap<String, CountMap>, unresolved: BTreeMap<String, CountMap> },
    Done { seq: u64 },
}

/// The receiving end of the snapshot stream is gone.
#[derive(Debug)]
pub struct StreamClosed;

/// Chunk a snapshot in order. `send` failing (webview gone) stops the stream.
pub fn stream_snapshot(snap: Snapshot, send: &mut dyn FnMut(IndexChunk) -> Result<(), StreamClosed>) -> Result<(), StreamClosed> {
    let Snapshot { seq, files, resolved, unresolved } = snap;
    for chunk in files.chunks(CHUNK_FILES) {
        send(IndexChunk::Files { files: chunk.to_vec() })?;
    }
    send(IndexChunk::Graph { resolved, unresolved })?;
    send(IndexChunk::Done { seq })
}

/// Streams the whole index over a Channel (never through `emit`). Waits up to 30 s for a running scan.
#[tauri::command]
pub async fn index_snapshot(on_event: Channel<IndexChunk>, index: State<'_, IndexState>) -> Result<(), AppError> {
    let state = index.inner().clone();
    let snap = tauri::async_runtime::spawn_blocking(move || state.snapshot(SNAPSHOT_WAIT))
        .await
        .map_err(|e| AppError::Io(std::io::Error::other(e.to_string())))?
        .map_err(|e| match e {
            SnapshotError::NoIndex => AppError::NoVault,
            SnapshotError::Timeout => AppError::Io(std::io::Error::other("index scan timed out")),
        })?;
    stream_snapshot(snap, &mut |c| on_event.send(c).map_err(|_| StreamClosed))
        .map_err(|_| AppError::Io(std::io::Error::other("snapshot channel closed")))
}
