//! `events_week` (LCC-19): the one read-only command over the event log. The webview names a week, never a path.

use crate::collector::EventCollector;
use crate::error::AppError;
use std::sync::Arc;
use tauri::State;

/// The text of `events-<week>.jsonl`, or `None` when the file is missing or over the 8 MiB read cap. `week` must be
/// `YYYY-Www`; anything else is refused before any file is opened.
#[tauri::command]
pub fn events_week(
    week: String,
    collector: State<'_, Arc<EventCollector>>,
) -> Result<Option<String>, AppError> {
    if !event_log::valid_week(&week) {
        return Err(AppError::Invalid("week (YYYY-Www)"));
    }
    Ok(event_log::read_week(collector.dir(), &week)?)
}
