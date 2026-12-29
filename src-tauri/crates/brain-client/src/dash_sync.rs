//! Refresh the dashboard cache from a control center (LCC-30 step 2) and read it back for the page.
//!
//! One refresh reads the overview, the 90-day health history and usage for 7, 28 and 90 days, one request each, and
//! merges every section into the brain's cache by the control center's own rule (`BrainStore::dash_put_section`): a
//! good read replaces the stored section, a failed one keeps the last good value with an error mark, a route the
//! control center's release lacks is "not available" and never a zero. A section is never dropped because another
//! failed.
//!
//! Section names (stored in `dash_section`): `overview` (identity and snapshot facts), `sec.<name>` for each section the
//! overview carries, `history`, `usage_7`, `usage_28`, `usage_90`. Series (`dash_point`): `health.<column>`.

use crate::cc_client::{CcError, ControlCenterClient, USAGE_WINDOWS};
use crate::dash::{DashSection, Fresh, Point, SectionState};
use crate::store::{BrainStore, StoreError};
use serde::Serialize;
use serde_json::{json, Value};

/// The sections the page always lists, in this order, before any `sec.*` the overview adds.
pub const FIXED_SECTIONS: &[&str] = &["overview", "history", "usage_7", "usage_28", "usage_90"];

/// What one refresh did, for the page's status line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RefreshReport {
    /// Sections replaced by a good read.
    pub read: Vec<String>,
    /// Sections whose newest read failed, with the error's code (the last good value stays).
    pub failed: Vec<(String, String)>,
    /// Sections the control center's release does not have.
    pub unavailable: Vec<String>,
}

/// What the page paints from, all from the cache.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DashboardSnapshot {
    pub now: i64,
    pub sections: Vec<DashSection>,
    pub metrics: Vec<String>,
}

fn sec_name(n: &str) -> String {
    let clean: String = n
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
        .take(40)
        .collect();
    format!("sec.{clean}")
}

fn fresh_of_error(e: &CcError) -> Fresh {
    match e {
        CcError::NotAvailable => Fresh::Unavailable,
        other => Fresh::Failed(other.to_string()), // the fixed message of its reason code
    }
}

struct Tally<'a> {
    store: &'a BrainStore,
    now: i64,
    rep: RefreshReport,
}

impl Tally<'_> {
    fn put(&mut self, name: &str, fresh: Fresh, code: Option<&str>) -> Result<(), StoreError> {
        let s = self.store.dash_put_section(name, fresh, self.now)?;
        match s.state {
            SectionState::Unavailable => self.rep.unavailable.push(name.to_string()),
            _ if s.error.is_some() => self
                .rep
                .failed
                .push((name.to_string(), code.unwrap_or("error").to_string())),
            _ => self.rep.read.push(name.to_string()),
        }
        Ok(())
    }
}

/// Read the control center and update the cache. A cache write error is returned; a failed read is recorded in the
/// cache and the report, not returned.
pub async fn refresh(
    store: &BrainStore,
    cc: &ControlCenterClient,
    now: i64,
) -> Result<RefreshReport, StoreError> {
    let mut t = Tally {
        store,
        now,
        rep: RefreshReport {
            read: vec![],
            failed: vec![],
            unavailable: vec![],
        },
    };

    // overview
    match cc.overview(false).await {
        Ok(ov) => {
            let meta = json!({
                "identity": ov.get("identity").cloned().unwrap_or(Value::Null),
                "snapshot": ov.get("snapshot").cloned().unwrap_or(Value::Null),
            });
            t.put("overview", Fresh::Good(SectionState::Ok, meta), None)?;
            let secs = ov
                .get("sections")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            for (name, s) in secs.iter().filter(|(k, _)| !k.starts_with("db_")) {
                let state = s.get("state").and_then(Value::as_str).unwrap_or("");
                let fresh = match state {
                    "ok" => Fresh::Good(SectionState::Ok, section_value(s)),
                    "partial" => Fresh::Good(SectionState::Partial, section_value(s)),
                    // the control center says it has nothing to read for this section on this brain
                    "na" => Fresh::Unavailable,
                    _ => Fresh::Failed("the control center could not read this section".into()),
                };
                let code =
                    (state != "ok" && state != "partial" && state != "na").then_some("section");
                t.put(&sec_name(name), fresh, code)?;
            }
        }
        Err(e) => {
            // keep what was good: every stored overview section shows the error
            let names: Vec<String> = store
                .dash_sections()?
                .into_iter()
                .map(|s| s.name)
                .filter(|n| n == "overview" || n.starts_with("sec."))
                .collect();
            let names = if names.is_empty() {
                vec!["overview".to_string()]
            } else {
                names
            };
            for n in names {
                t.put(&n, fresh_of_error(&e), Some(e.code()))?;
            }
        }
    }

    // health history, 90 days at once: the page slices it into 7, 28 and 90
    match cc.health_history(90).await {
        Ok(h) => {
            let mut series: std::collections::BTreeMap<String, Vec<Point>> = Default::default();
            for r in &h.rows {
                for (k, v) in &r.values {
                    series.entry(k.clone()).or_default().push(Point {
                        ts: r.ts,
                        value: *v,
                    });
                }
            }
            for (col, pts) in &series {
                // a column name the store refuses (odd characters) is skipped, not fatal
                let _ = store.dash_put_points(&format!("health.{col}"), pts, now);
            }
            let cols: Vec<&String> = series.keys().collect();
            t.put(
                "history",
                Fresh::Good(
                    SectionState::Ok,
                    json!({"rows": h.rows.len(), "columns": cols}),
                ),
                None,
            )?;
        }
        Err(e) => t.put("history", fresh_of_error(&e), Some(e.code()))?,
    }

    // usage per window
    for &days in USAGE_WINDOWS {
        let name = format!("usage_{days}");
        match cc.usage(days).await {
            Ok(u) => {
                let status = u
                    .get("status")
                    .and_then(Value::as_str)
                    .unwrap_or("ok")
                    .to_string();
                let fresh = match status.as_str() {
                    "ok" => Fresh::Good(SectionState::Ok, u),
                    "partial" => Fresh::Good(SectionState::Partial, u),
                    // the usage view is off on this control center (no brain database read)
                    "off" => Fresh::Unavailable,
                    _ => Fresh::Failed("the control center could not read usage".into()),
                };
                let code = (status == "failed").then_some("usage");
                t.put(&name, fresh, code)?;
            }
            Err(e) => t.put(&name, fresh_of_error(&e), Some(e.code()))?,
        }
    }
    Ok(t.rep)
}

fn section_value(s: &Value) -> Value {
    json!({"count": s.get("count").cloned().unwrap_or(Value::Null), "data": s.get("data").cloned().unwrap_or(Value::Null)})
}

/// The page's view of the cache: every fixed section (unread if never read), then every `sec.*` stored.
pub fn snapshot(store: &BrainStore, now: i64) -> Result<DashboardSnapshot, StoreError> {
    let stored = store.dash_sections()?;
    let mut sections: Vec<DashSection> = FIXED_SECTIONS
        .iter()
        .map(|n| {
            stored
                .iter()
                .find(|s| s.name == *n)
                .cloned()
                .unwrap_or_else(|| DashSection::unread(n))
        })
        .collect();
    sections.extend(stored.into_iter().filter(|s| s.name.starts_with("sec.")));
    Ok(DashboardSnapshot {
        now,
        sections,
        metrics: store.dash_metrics()?,
    })
}

/// A series over the last `days` (7, 28 or 90) from the cache.
pub fn history(
    store: &BrainStore,
    metric: &str,
    days: i64,
    now: i64,
) -> Result<Vec<Point>, StoreError> {
    store.dash_points(metric, days, now)
}
