//! Snapshot cadence and retention (Obsidian "File recovery" defaults).

/// Minimum spacing between automatic snapshots of one file.
pub const INTERVAL_MS: i64 = 5 * 60 * 1000;
/// Snapshots older than this are swept.
pub const RETENTION_MS: i64 = 7 * 24 * 60 * 60 * 1000;
/// Content larger than this is never snapshotted.
pub const MAX_BYTES: usize = 5 * 1024 * 1024;
/// Maximum entries returned by `list`.
pub const MAX_LIST: usize = 200;

/// Only notes and canvases are recoverable.
pub fn eligible_path(path: &str) -> bool {
    let p = path.to_ascii_lowercase();
    p.ends_with(".md") || p.ends_with(".canvas")
}

/// True when an automatic snapshot is due given the newest existing one.
pub fn due(now_ms: i64, latest_ts: Option<i64>) -> bool {
    latest_ts.is_none_or(|t| now_ms - t >= INTERVAL_MS)
}

/// True when a snapshot taken at `ts` is past retention at `now_ms` (strictly older than 7 days).
pub fn expired(now_ms: i64, ts: i64) -> bool {
    now_ms - ts > RETENTION_MS
}
