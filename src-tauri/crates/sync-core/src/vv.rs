//! Per-device version vectors — the concurrency primitive conflict detection is built on (D-14).
//!
//! Timestamps / last-write-wins cannot tell "newer" from "concurrent" and silently drop an edit,
//! violating the lossless SYNC-02 invariant. A version vector can, so it is the correct primitive
//! (03-RESEARCH Pattern 2). The comparison logic here is pure and is unit-tested now; the engine
//! that consumes it (fast-forward vs. conflict copy) lands in a later plan.

use crate::types::DeviceId;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Relationship between two version vectors (03-RESEARCH Pattern 2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VvOrder {
    /// Identical counters on every device.
    Equal,
    /// `self` is strictly newer: `self >= other` on every device and differs on at least one.
    Dominates,
    /// `other` is strictly newer.
    DominatedBy,
    /// Neither dominates — a genuine concurrent edit → conflict.
    Concurrent,
}

/// Map of `device_id -> monotonic counter`. A missing device is treated as counter `0`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionVector(BTreeMap<DeviceId, u64>);

impl VersionVector {
    pub fn new() -> Self {
        Self(BTreeMap::new())
    }

    /// Counter for `device` (absent = 0).
    pub fn get(&self, device: &DeviceId) -> u64 {
        self.0.get(device).copied().unwrap_or(0)
    }

    /// Increment this device's counter — call on every local user save for the file.
    pub fn bump(&mut self, device: &DeviceId) {
        *self.0.entry(device.clone()).or_insert(0) += 1;
    }

    /// Set this device's counter to `n` (used when applying a known remote base).
    pub fn set(&mut self, device: &DeviceId, n: u64) {
        self.0.insert(device.clone(), n);
    }

    /// Every device this vector carries a (possibly zero) counter for, in deterministic key order.
    /// Used by the conflict engine to name a conflict copy after the device that made the concurrent
    /// edit (D-14, 03-RESEARCH Pattern 3).
    pub fn devices(&self) -> Vec<DeviceId> {
        self.0.keys().cloned().collect()
    }

    /// The device by which `self` most leads `baseline` — i.e. the source of a concurrent edit (the
    /// device with the greatest positive `self - baseline` counter delta; ties broken by key order).
    /// Returns `None` when `self` leads nowhere. Used to attribute a conflict copy (D-14).
    pub fn leading_device(&self, baseline: &VersionVector) -> Option<DeviceId> {
        self.0
            .keys()
            .filter(|d| self.get(d) > baseline.get(d))
            .max_by(|a, b| {
                let da = self.get(a) - baseline.get(a);
                let db = self.get(b) - baseline.get(b);
                da.cmp(&db).then_with(|| a.cmp(b))
            })
            .cloned()
    }

    /// Per-device max merge (used after a fast-forward / conflict resolution).
    pub fn merge(&mut self, other: &VersionVector) {
        for (device, &n) in &other.0 {
            let slot = self.0.entry(device.clone()).or_insert(0);
            if n > *slot {
                *slot = n;
            }
        }
    }

    /// Compare against `other` following Pattern 2 exactly:
    /// `L == R` → Equal; `L >= R && L != R` → Dominates; `R >= L` → DominatedBy; else Concurrent.
    ///
    /// Named `compare` (not `cmp`) because this is a partial order, not [`Ord`].
    pub fn compare(&self, other: &VersionVector) -> VvOrder {
        let mut self_gt = false; // some device where self > other
        let mut other_gt = false; // some device where other > self
        for device in self.0.keys().chain(other.0.keys()) {
            let l = self.get(device);
            let r = other.get(device);
            if l > r {
                self_gt = true;
            } else if r > l {
                other_gt = true;
            }
        }
        match (self_gt, other_gt) {
            (false, false) => VvOrder::Equal,
            (true, false) => VvOrder::Dominates,
            (false, true) => VvOrder::DominatedBy,
            (true, true) => VvOrder::Concurrent,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dev(s: &str) -> DeviceId {
        DeviceId::new(s)
    }

    fn vv(pairs: &[(&str, u64)]) -> VersionVector {
        let mut v = VersionVector::new();
        for (d, n) in pairs {
            v.set(&dev(d), *n);
        }
        v
    }

    #[test]
    fn empty_vectors_are_equal() {
        assert_eq!(VersionVector::new().compare(&VersionVector::new()), VvOrder::Equal);
    }

    #[test]
    fn equal_when_counters_match() {
        let a = vv(&[("a", 2), ("b", 1)]);
        let b = vv(&[("b", 1), ("a", 2)]);
        assert_eq!(a.compare(&b), VvOrder::Equal);
    }

    #[test]
    fn missing_device_counts_as_zero() {
        // {a:1} vs {} → a dominates (a:1 >= a:0 everywhere, differs on a).
        assert_eq!(vv(&[("a", 1)]).compare(&VersionVector::new()), VvOrder::Dominates);
        assert_eq!(VersionVector::new().compare(&vv(&[("a", 1)])), VvOrder::DominatedBy);
    }

    #[test]
    fn dominates_when_strictly_ahead() {
        let newer = vv(&[("a", 3), ("b", 2)]);
        let older = vv(&[("a", 2), ("b", 2)]);
        assert_eq!(newer.compare(&older), VvOrder::Dominates);
        assert_eq!(older.compare(&newer), VvOrder::DominatedBy);
    }

    #[test]
    fn concurrent_when_each_leads_somewhere() {
        // a leads on device "a", b leads on device "b" → neither dominates → conflict.
        let a = vv(&[("a", 2), ("b", 1)]);
        let b = vv(&[("a", 1), ("b", 2)]);
        assert_eq!(a.compare(&b), VvOrder::Concurrent);
        assert_eq!(b.compare(&a), VvOrder::Concurrent);
    }

    #[test]
    fn bump_moves_from_dominated_to_concurrent_or_dominates() {
        let base = vv(&[("a", 1), ("b", 1)]);
        let mut mine = base.clone();
        mine.bump(&dev("a")); // {a:2, b:1}
        assert_eq!(mine.compare(&base), VvOrder::Dominates);

        let mut theirs = base.clone();
        theirs.bump(&dev("b")); // {a:1, b:2} — concurrent with mine
        assert_eq!(mine.compare(&theirs), VvOrder::Concurrent);
    }

    #[test]
    fn merge_takes_per_device_max() {
        let mut a = vv(&[("a", 3), ("b", 1)]);
        let b = vv(&[("a", 1), ("b", 5), ("c", 2)]);
        a.merge(&b);
        assert_eq!(a, vv(&[("a", 3), ("b", 5), ("c", 2)]));
    }

    #[test]
    fn version_vector_round_trips_through_json() {
        let a = vv(&[("a", 3), ("b", 1)]);
        let json = serde_json::to_string(&a).unwrap();
        let back: VersionVector = serde_json::from_str(&json).unwrap();
        assert_eq!(a, back);
    }
}
