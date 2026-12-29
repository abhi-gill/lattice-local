//! Dashboard cache (LCC-30): the last good snapshot of each dashboard section and the fetched series,
//! in the per-brain `brain.db` (`dash_section`, `dash_point`; schema in `store.rs`).
//!
//! What goes in: counts, names, states and times only. No secret and no page text:
//! - `project()` copies a control-center answer through an allow-list: numbers and booleans anywhere, strings only under
//!   the keys in `NAME_KEYS` (short, control characters dropped), everything else is dropped. A free-text field such as
//!   a page body, title or message is therefore never stored, whatever the control center sends.
//! - an error text is cut to `MAX_ERROR` characters and stripped of control characters.
//! - a section value is at most `MAX_VALUE_BYTES`, a metric has at most `MAX_POINTS_PER_METRIC` points and the table at
//!   most `MAX_METRICS` metrics, so the cache stays far below the 50 MiB cap of the brain's store (it is a few hundred
//!   KiB at most).
//!
//! A failed read never overwrites a good value: `put_section` with `Fresh::Failed` keeps the stored value and
//! sets its `error`; a section with no good value is "unread".

use crate::store::{BrainStore, StoreError};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Dashboard points older than this are pruned.
pub const KEEP_DAYS: i64 = 90;
pub const MAX_VALUE_BYTES: usize = 256 * 1024;
pub const MAX_ERROR: usize = 200;
pub const MAX_METRICS: i64 = 64;
pub const MAX_POINTS_PER_METRIC: i64 = 2_400; // hourly for 90 days is 2160
const MAX_STRING: usize = 80;
const MAX_ITEMS: usize = 100;
const MAX_DEPTH: usize = 5;

/// The only keys under which a string survives `project`. Names and states, not text.
pub const NAME_KEYS: &[&str] = &[
    "name",
    "type",
    "kind",
    "status",
    "state",
    "scope",
    "source",
    "flag",
    "label",
    "token_name",
    // times (ISO strings)
    "at",
    "read_at",
    "last_used",
    "created_at",
    "from",
    "to",
    "generated_at",
];

/// What a section shows. `Unavailable` is a route the control center's release does not have: a fact about that
/// control center, shown as "not available on this control center", never as 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SectionState {
    Ok,
    Partial,
    Error,
    Unavailable,
    /// No good value was ever read.
    Unread,
}

impl SectionState {
    fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Partial => "partial",
            Self::Error => "error",
            Self::Unavailable => "unavailable",
            Self::Unread => "unread",
        }
    }
    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "ok" => Self::Ok,
            "partial" => Self::Partial,
            "error" => Self::Error,
            "unavailable" => Self::Unavailable,
            "unread" => Self::Unread,
            _ => return None,
        })
    }
    /// A state whose value is a real reading.
    pub fn is_good(self) -> bool {
        matches!(self, Self::Ok | Self::Partial)
    }
}

/// One section as stored and shown.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DashSection {
    pub name: String,
    pub state: SectionState,
    /// Unix seconds of the last good read; `None` while unread (or unavailable).
    pub read_at: Option<i64>,
    /// The last good, projected value. `None` while unread: never `0` and never `{}` standing in for it.
    pub value: Option<Value>,
    /// Why the newest read failed, when the value shown is an older good one (or there is none).
    pub error: Option<String>,
}

impl DashSection {
    pub fn unread(name: &str) -> Self {
        Self {
            name: name.to_string(),
            state: SectionState::Unread,
            read_at: None,
            value: None,
            error: None,
        }
    }
}

/// The result of one section's newest read.
#[derive(Debug, Clone, PartialEq)]
pub enum Fresh {
    /// A good reading (`Ok` or `Partial`) with its value, already projected.
    Good(SectionState, Value),
    /// The route is missing on this control center's release.
    Unavailable,
    /// The read failed: the old good value stays and shows this.
    Failed(String),
}

/// One point of a series.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub ts: i64,
    pub value: f64,
}

fn clean_text(s: &str, max: usize) -> String {
    s.chars().filter(|c| !c.is_control()).take(max).collect()
}

/// Copy `v` keeping numbers, booleans and names only (see the module docs). Null and unknown shapes are dropped.
pub fn project(v: &Value) -> Value {
    fn go(v: &Value, key: Option<&str>, depth: usize) -> Option<Value> {
        if depth > MAX_DEPTH {
            return None;
        }
        match v {
            Value::Number(_) | Value::Bool(_) => Some(v.clone()),
            Value::String(s) => key
                .filter(|k| NAME_KEYS.contains(k))
                .map(|_| Value::String(clean_text(s, MAX_STRING))),
            Value::Array(a) => {
                let items: Vec<Value> = a
                    .iter()
                    .take(MAX_ITEMS)
                    .filter_map(|x| go(x, key, depth + 1))
                    .collect();
                Some(Value::Array(items))
            }
            Value::Object(m) => {
                let mut out = Map::new();
                for (k, x) in m.iter().take(MAX_ITEMS) {
                    if let Some(p) = go(x, Some(k), depth + 1) {
                        out.insert(clean_text(k, MAX_STRING), p);
                    }
                }
                Some(Value::Object(out))
            }
            Value::Null => None,
        }
    }
    go(v, None, 0).unwrap_or(Value::Null)
}

fn valid_metric(m: &str) -> bool {
    !m.is_empty()
        && m.len() <= 64
        && m.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

fn valid_section(n: &str) -> bool {
    valid_metric(n)
}

impl BrainStore {
    /// Merge one section's newest read into the stored one (the control center's own rule): a good read replaces it
    /// and stamps `now`; an unavailable route replaces it (a route this release lacks is a fact); a failed read keeps
    /// the last good value and its time and records why.
    pub fn dash_put_section(
        &self,
        name: &str,
        fresh: Fresh,
        now: i64,
    ) -> Result<DashSection, StoreError> {
        if !valid_section(name) {
            return Err(StoreError::Storage);
        }
        let prev = self.dash_section(name)?;
        let next = match fresh {
            Fresh::Good(state, value) if state.is_good() => {
                let value = project(&value);
                if serde_json::to_vec(&value)
                    .map(|b| b.len())
                    .unwrap_or(usize::MAX)
                    > MAX_VALUE_BYTES
                {
                    return self.dash_put_section(
                        name,
                        Fresh::Failed("answer too large".into()),
                        now,
                    );
                }
                DashSection {
                    name: name.into(),
                    state,
                    read_at: Some(now),
                    value: Some(value),
                    error: None,
                }
            }
            Fresh::Good(..) => return Err(StoreError::Storage),
            Fresh::Unavailable => DashSection {
                name: name.into(),
                state: SectionState::Unavailable,
                read_at: None,
                value: None,
                error: None,
            },
            Fresh::Failed(why) => {
                let why = Some(clean_text(&why, MAX_ERROR));
                if prev.state.is_good() {
                    DashSection { error: why, ..prev }
                } else {
                    DashSection {
                        name: name.into(),
                        state: SectionState::Error,
                        error: why,
                        ..DashSection::unread(name)
                    }
                }
            }
        };
        let json = next.value.as_ref().map(|v| v.to_string());
        self.with_conn(|c| {
            c.execute(
                "INSERT OR REPLACE INTO dash_section(name, state, read_at, value_json, error) VALUES(?1,?2,?3,?4,?5)",
                params![next.name, next.state.as_str(), next.read_at, json, next.error],
            )
        })?;
        Ok(next)
    }

    /// One section as stored, or the unread placeholder.
    pub fn dash_section(&self, name: &str) -> Result<DashSection, StoreError> {
        let row = self.with_conn(|c| {
            c.query_row(
                "SELECT state, read_at, value_json, error FROM dash_section WHERE name=?1",
                params![name],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, Option<i64>>(1)?,
                        r.get::<_, Option<String>>(2)?,
                        r.get::<_, Option<String>>(3)?,
                    ))
                },
            )
            .optional()
        })?;
        Ok(match row {
            None => DashSection::unread(name),
            Some((state, read_at, json, error)) => {
                // A row this build cannot read is "unread", not a guess.
                let state = SectionState::parse(&state);
                let value = json
                    .as_deref()
                    .and_then(|j| serde_json::from_str::<Value>(j).ok());
                match state {
                    Some(state) => DashSection {
                        name: name.into(),
                        state,
                        read_at,
                        value,
                        error,
                    },
                    None => DashSection::unread(name),
                }
            }
        })
    }

    /// Every stored section, by name.
    pub fn dash_sections(&self) -> Result<Vec<DashSection>, StoreError> {
        let names: Vec<String> = self.with_conn(|c| {
            let mut st = c.prepare("SELECT name FROM dash_section ORDER BY name")?;
            let rows = st.query_map([], |r| r.get::<_, String>(0))?;
            rows.collect()
        })?;
        names.iter().map(|n| self.dash_section(n)).collect()
    }

    /// Store a fetched series (replacing a point with the same timestamp), then prune: points older than 90 days before
    /// `now`, and the oldest beyond the per-metric cap. Non-finite values are skipped.
    pub fn dash_put_points(
        &self,
        metric: &str,
        points: &[Point],
        now: i64,
    ) -> Result<usize, StoreError> {
        if !valid_metric(metric) {
            return Err(StoreError::Storage);
        }
        let known: i64 = self.with_conn(|c| {
            c.query_row(
                "SELECT COUNT(DISTINCT metric) FROM dash_point WHERE metric <> ?1",
                params![metric],
                |r| r.get(0),
            )
        })?;
        if known >= MAX_METRICS {
            return Err(StoreError::Storage);
        }
        let floor = now - KEEP_DAYS * 86_400;
        let mut n = 0;
        self.with_conn(|c| {
            let tx = c.unchecked_transaction()?;
            for p in points
                .iter()
                .filter(|p| p.value.is_finite() && p.ts >= floor)
            {
                tx.execute(
                    "INSERT OR REPLACE INTO dash_point(metric, ts, value) VALUES(?1,?2,?3)",
                    params![metric, p.ts, p.value],
                )?;
                n += 1;
            }
            tx.execute("DELETE FROM dash_point WHERE ts < ?1", params![floor])?;
            tx.execute(
                "DELETE FROM dash_point WHERE metric=?1 AND ts NOT IN
                   (SELECT ts FROM dash_point WHERE metric=?1 ORDER BY ts DESC LIMIT ?2)",
                params![metric, MAX_POINTS_PER_METRIC],
            )?;
            tx.commit()
        })?;
        Ok(n)
    }

    /// The points of a metric over the last `days` days before `now`, oldest first.
    pub fn dash_points(&self, metric: &str, days: i64, now: i64) -> Result<Vec<Point>, StoreError> {
        let since = now - days.clamp(1, KEEP_DAYS) * 86_400;
        self.with_conn(|c| {
            let mut st = c.prepare(
                "SELECT ts, value FROM dash_point WHERE metric=?1 AND ts>=?2 ORDER BY ts",
            )?;
            let rows = st.query_map(params![metric, since], |r| {
                Ok(Point {
                    ts: r.get(0)?,
                    value: r.get(1)?,
                })
            })?;
            rows.collect::<rusqlite::Result<Vec<_>>>()
        })
    }

    /// The metrics that have points.
    pub fn dash_metrics(&self) -> Result<Vec<String>, StoreError> {
        self.with_conn(|c| {
            let mut st = c.prepare("SELECT DISTINCT metric FROM dash_point ORDER BY metric")?;
            let rows = st.query_map([], |r| r.get::<_, String>(0))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn project_keeps_numbers_and_names_and_drops_text() {
        let v = json!({
            "count": 12, "ok": true, "body": "page text that must not be kept",
            "by_type": {"project": 4, "note": 2},
            "tokens": [{"name": "asks", "last_used": "2026-11-20T00:00:00Z", "secret": "gbrain_tok_abcdef"}],
            "title": "A private page title", "none": null
        });
        let p = project(&v);
        assert_eq!(
            p,
            json!({"count": 12, "ok": true, "by_type": {"project": 4, "note": 2}, "tokens": [{"name": "asks", "last_used": "2026-11-20T00:00:00Z"}]})
        );
        let s = p.to_string();
        assert!(
            !s.contains("page text") && !s.contains("gbrain_tok") && !s.contains("private page")
        );
    }

    #[test]
    fn project_caps_strings_depth_and_items() {
        let long = "x".repeat(500);
        let p = project(&json!({"name": long}));
        assert_eq!(p["name"].as_str().unwrap().len(), MAX_STRING);
        let many: Vec<Value> = (0..500).map(Value::from).collect();
        assert_eq!(
            project(&json!({"n": many}))["n"].as_array().unwrap().len(),
            MAX_ITEMS
        );
        let mut deep = json!(1);
        for _ in 0..20 {
            deep = json!({ "a": deep });
        }
        assert!(
            !project(&deep).to_string().contains('1'),
            "past the depth limit nothing is kept"
        );
    }

    #[test]
    fn control_characters_are_dropped() {
        assert_eq!(
            project(&json!({"name": "a\u{0}b\nc\u{1b}[31m"}))["name"],
            "abc[31m"
        );
    }
}
