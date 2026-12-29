//! Shared sync vocabulary types, defined once (D-03, D-06, D-14). These are the fixed contracts
//! every later sync plan builds against — not re-derived per plan.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;

/// Stable per-vault device identifier (uuid v4). App-private and used as a version-vector key.
/// **Not a secret** — safe to log and to carry on the wire. Rendered as a plain string so it is a
/// valid JSON map key inside a [`crate::vv::VersionVector`].
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DeviceId(String);

impl DeviceId {
    pub fn new(s: impl Into<String>) -> Self {
        Self(s.into())
    }
    /// Generate a fresh random device id (uuid v4).
    pub fn generate() -> Self {
        Self(uuid::Uuid::new_v4().to_string())
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for DeviceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

// Manual string (de)serialization so a DeviceId is a valid JSON object key when a VersionVector
// (a map keyed by DeviceId) is serialized.
impl Serialize for DeviceId {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for DeviceId {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(Self(String::deserialize(d)?))
    }
}

/// Opaque per-file identifier (uuid v4) assigned at file creation (D-06). The server indexes blobs
/// by this and **never sees a plaintext path**; all path logic stays client-side.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct FileId(String);

impl FileId {
    pub fn new(s: impl Into<String>) -> Self {
        Self(s.into())
    }
    /// Generate a fresh random, opaque file id (uuid v4).
    pub fn generate() -> Self {
        Self(uuid::Uuid::new_v4().to_string())
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for FileId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Content hash (blake3, hex-encoded) used for delta detection and content-addressed blobs.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ContentHash(String);

impl ContentHash {
    pub fn new(hex: impl Into<String>) -> Self {
        Self(hex.into())
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ContentHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
