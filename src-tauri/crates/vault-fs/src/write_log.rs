//! Path -> sha256 table of our own recent writes, so the watcher can drop self-echoes.
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub struct WriteLog {
    inner: Mutex<HashMap<String, (String, Instant)>>,
    ttl: Duration,
}

impl Default for WriteLog {
    fn default() -> Self {
        Self::new()
    }
}

impl WriteLog {
    pub fn new() -> Self {
        Self::with_ttl(Duration::from_secs(5))
    }

    pub fn with_ttl(ttl: Duration) -> Self {
        Self { inner: Mutex::new(HashMap::new()), ttl }
    }

    pub fn record(&self, path: &str, sha: &str) {
        self.record_at(path, sha, Instant::now());
    }

    pub fn matches(&self, path: &str, sha: &str) -> bool {
        self.matches_at(path, sha, Instant::now())
    }

    pub fn record_at(&self, path: &str, sha: &str, now: Instant) {
        let mut m = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let ttl = self.ttl;
        m.retain(|_, (_, t)| now.saturating_duration_since(*t) < ttl);
        m.insert(path.to_string(), (sha.to_string(), now));
    }

    /// True when a live (unexpired) entry exists for the path, whatever its sha.
    pub fn has_entry(&self, path: &str) -> bool {
        let mut m = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let (ttl, now) = (self.ttl, Instant::now());
        m.retain(|_, (_, t)| now.saturating_duration_since(*t) < ttl);
        m.contains_key(path)
    }

    /// Does not consume the entry: one atomic write can yield several notify events.
    pub fn matches_at(&self, path: &str, sha: &str, now: Instant) -> bool {
        let mut m = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let ttl = self.ttl;
        m.retain(|_, (_, t)| now.saturating_duration_since(*t) < ttl);
        m.get(path).is_some_and(|(s, _)| s == sha)
    }
}
