//! Brain identity types: validated `BrainId`, single-target `WriteTarget`, multi-brain `ReadScope`.

use crate::error::BrainError;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;

/// Validated brain identifier: `^[a-z0-9][a-z0-9-]{0,40}$`, minus reserved words.
/// Safe as a keychain account component and as a directory name.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BrainId(String);

impl BrainId {
    pub fn parse(s: &str) -> Result<Self, BrainError> {
        let b = s.as_bytes();
        let ok = !b.is_empty()
            && b.len() <= 41
            && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
            && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-');
        if !ok || s == "all" || s == "none" {
            return Err(BrainError::Invalid("invalid brain id"));
        }
        Ok(Self(s.to_string()))
    }

    pub fn generate() -> Self {
        let hex = uuid::Uuid::new_v4().simple().to_string();
        Self(format!("b{}", &hex[..12]))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for BrainId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Serialize for BrainId {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for BrainId {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Self::parse(&s).map_err(serde::de::Error::custom)
    }
}

/// Target of a write: exactly one brain. Deliberately has no conversion from any collection,
/// so a fan-out write cannot be expressed (D-05, D-06).
///
/// ```compile_fail
/// use brain_client::{BrainId, WriteTarget};
/// let ids = vec![BrainId::generate(), BrainId::generate()];
/// let _ = WriteTarget::from(ids);
/// ```
///
/// ```compile_fail
/// use brain_client::{BrainId, WriteTarget};
/// let ids = vec![BrainId::generate()];
/// let _: WriteTarget = ids.into_iter().collect();
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WriteTarget(BrainId);

impl WriteTarget {
    pub fn new(id: BrainId) -> Self {
        Self(id)
    }
    pub fn id(&self) -> &BrainId {
        &self.0
    }
}

/// Set of brains a read may span: 1..=8 distinct ids, order preserved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadScope(Vec<BrainId>);

impl ReadScope {
    pub const MAX: usize = 8;

    pub fn new(ids: Vec<BrainId>) -> Result<Self, BrainError> {
        let mut out: Vec<BrainId> = Vec::with_capacity(ids.len());
        for id in ids {
            if !out.contains(&id) {
                out.push(id);
            }
        }
        if out.is_empty() {
            return Err(BrainError::Invalid("empty read scope"));
        }
        if out.len() > Self::MAX {
            return Err(BrainError::Invalid("read scope too large"));
        }
        Ok(Self(out))
    }
    pub fn ids(&self) -> &[BrainId] {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_valid() {
        for s in ["a", "0", "gbrain", "my-brain-2", &"a".repeat(41)] {
            assert!(BrainId::parse(s).is_ok(), "{s}");
        }
    }

    #[test]
    fn rejects_bad() {
        let long = "a".repeat(42);
        for s in ["", "*", "all", "none", "A", "a,b", "a b", "../x", "a/b", "a:b", "-a", "a.b", &long] {
            assert!(BrainId::parse(s).is_err(), "{s}");
        }
    }

    #[test]
    fn generate_parses() {
        for _ in 0..50 {
            let g = BrainId::generate();
            assert_eq!(g.as_str().len(), 13);
            assert!(BrainId::parse(g.as_str()).is_ok());
        }
    }

    #[test]
    fn generated_ids_differ() {
        assert_ne!(BrainId::generate(), BrainId::generate());
    }

    #[test]
    fn id_satisfies_secret_key() {
        let id = BrainId::generate();
        let kind = "brain";
        assert!(secrets::SecretKey::new(kind, id.as_str()).is_ok());
    }

    #[test]
    fn serde_validates() {
        let id: BrainId = serde_json::from_str("\"abc\"").unwrap();
        assert_eq!(serde_json::to_string(&id).unwrap(), "\"abc\"");
        assert!(serde_json::from_str::<BrainId>("\"../x\"").is_err());
        assert!(serde_json::from_str::<BrainId>("\"*\"").is_err());
    }

    #[test]
    fn write_target_single() {
        let id = BrainId::parse("x").unwrap();
        assert_eq!(WriteTarget::new(id.clone()).id(), &id);
    }

    #[test]
    fn scope_rules() {
        let a = BrainId::parse("a").unwrap();
        let b = BrainId::parse("b").unwrap();
        assert!(ReadScope::new(vec![]).is_err());
        let s = ReadScope::new(vec![b.clone(), a.clone(), b.clone()]).unwrap();
        assert_eq!(s.ids(), &[b, a]);
        let nine: Vec<_> = (0..9).map(|i| BrainId::parse(&format!("b{i}")).unwrap()).collect();
        assert!(ReadScope::new(nine).is_err());
        let eight: Vec<_> = (0..8).map(|i| BrainId::parse(&format!("b{i}")).unwrap()).collect();
        assert!(ReadScope::new(eight).is_ok());
    }
}
