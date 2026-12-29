//! Single active vault search. Starting a search cancels the previous one; ids let the webview ignore
//! stale events. Nothing here records queries or paths.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Inner {
    current: Mutex<Option<(u64, Arc<AtomicBool>)>>,
    next_id: AtomicU64,
}

/// Cheap to clone (an `Arc`); managed by Tauri and cloned into the blocking search task.
#[derive(Clone, Default)]
pub struct SearchState(Arc<Inner>);

impl SearchState {
    /// Cancel the previous search (if any) and register a new one. Ids start at 1.
    pub fn begin(&self) -> (u64, Arc<AtomicBool>) {
        let id = self.0.next_id.fetch_add(1, Ordering::SeqCst) + 1;
        let flag = Arc::new(AtomicBool::new(false));
        let mut cur = self.0.current.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((_, old)) = cur.replace((id, flag.clone())) {
            old.store(true, Ordering::SeqCst);
        }
        (id, flag)
    }

    /// Cancel search `id` if it is the current one; unknown or stale ids are ignored.
    pub fn cancel(&self, id: u64) -> bool {
        let cur = self.0.current.lock().unwrap_or_else(|p| p.into_inner());
        match cur.as_ref() {
            Some((cid, flag)) if *cid == id => {
                flag.store(true, Ordering::SeqCst);
                true
            }
            _ => false,
        }
    }

    /// Forget `id` once its run is over (no-op when a newer search already replaced it).
    pub fn finish(&self, id: u64) {
        let mut cur = self.0.current.lock().unwrap_or_else(|p| p.into_inner());
        if cur.as_ref().is_some_and(|(cid, _)| *cid == id) {
            *cur = None;
        }
    }
}
