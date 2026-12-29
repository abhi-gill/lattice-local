//! Validated JSON key/value store in the Tauri app-data dir (UI state only, never secrets).
//! File mode 0600 on unix. Keys starting with `_` are reserved for Rust-internal use.

use crate::error::AppError;
use serde_json::{Map, Value};
use std::path::PathBuf;
use std::sync::Mutex;

pub const MAX_VALUE_BYTES: usize = 262_144;
pub const MAX_KEY_LEN: usize = 96;
pub const LAST_VAULT_KEY: &str = "_last_vault";

/// Stable identity of a vault: first 16 hex of sha256(canonical root path).
pub fn vault_id(root: &vault_fs::VaultRoot) -> String {
    vault_fs::hex_sha256(root.path().to_string_lossy().as_bytes())[..16].to_string()
}

pub struct KvStore {
    path: PathBuf,
    cache: Mutex<Map<String, Value>>,
}

/// `^[a-z0-9][a-z0-9:_.-]{0,95}$`
fn valid_key(k: &str) -> bool {
    let b = k.as_bytes();
    if b.is_empty() || b.len() > MAX_KEY_LEN {
        return false;
    }
    let first = b[0].is_ascii_lowercase() || b[0].is_ascii_digit();
    first && b[1..].iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b':' | b'_' | b'.' | b'-'))
}

impl KvStore {
    pub fn open(dir: impl Into<PathBuf>) -> Result<Self, AppError> {
        let dir = dir.into();
        std::fs::create_dir_all(&dir)?;
        let path = dir.join("state.json");
        let cache = match std::fs::read(&path) {
            Ok(b) => match serde_json::from_slice::<Value>(&b) {
                Ok(Value::Object(m)) => m,
                _ => Map::new(), // corrupt file: start empty, never crash on UI state
            },
            Err(_) => Map::new(),
        };
        Ok(Self { path, cache: Mutex::new(cache) })
    }

    pub fn get(&self, key: &str) -> Result<Option<String>, AppError> {
        if !valid_key(key) {
            return Err(AppError::Invalid("key"));
        }
        Ok(self.get_internal(key))
    }

    pub fn set(&self, key: &str, value: &str) -> Result<(), AppError> {
        if !valid_key(key) {
            return Err(AppError::Invalid("key"));
        }
        if value.len() > MAX_VALUE_BYTES {
            return Err(AppError::Invalid("value too large"));
        }
        self.set_internal(key, value)
    }

    pub fn get_internal(&self, key: &str) -> Option<String> {
        let c = self.cache.lock().unwrap_or_else(|p| p.into_inner());
        c.get(key).and_then(|v| v.as_str()).map(str::to_string)
    }

    /// Bypasses key rules; only Rust code may call this (reserved `_` keys).
    pub fn set_internal(&self, key: &str, value: &str) -> Result<(), AppError> {
        let mut c = self.cache.lock().unwrap_or_else(|p| p.into_inner());
        c.insert(key.to_string(), Value::String(value.to_string()));
        let bytes = serde_json::to_vec(&*c).map_err(|e| AppError::Io(std::io::Error::other(e.to_string())))?;
        vault_fs::atomic_write(&self.path, &bytes).map_err(AppError::from)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&self.path, std::fs::Permissions::from_mode(0o600))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (tempfile::TempDir, KvStore) {
        let d = tempfile::tempdir().unwrap();
        let s = KvStore::open(d.path()).unwrap();
        (d, s)
    }

    #[test]
    fn kv_roundtrip_and_persist() {
        let (d, s) = store();
        assert_eq!(s.get("explorer:collapsed:abc").unwrap(), None);
        s.set("explorer:collapsed:abc", "[\"a\"]").unwrap();
        assert_eq!(s.get("explorer:collapsed:abc").unwrap().as_deref(), Some("[\"a\"]"));
        let again = KvStore::open(d.path()).unwrap();
        assert_eq!(again.get("explorer:collapsed:abc").unwrap().as_deref(), Some("[\"a\"]"));
    }

    #[test]
    fn kv_rejects_invalid_keys() {
        let (_d, s) = store();
        for k in ["", "Upper", "-lead", "has space", "a/b", &"a".repeat(97)] {
            assert!(s.set(k, "x").is_err(), "{k}");
            assert!(s.get(k).is_err(), "{k}");
        }
        assert!(s.set(&"a".repeat(96), "x").is_ok());
    }

    #[test]
    fn kv_rejects_oversize_value() {
        let (_d, s) = store();
        assert!(s.set("k", &"x".repeat(MAX_VALUE_BYTES + 1)).is_err());
        assert!(s.set("k", &"x".repeat(MAX_VALUE_BYTES)).is_ok());
    }

    #[test]
    fn kv_reserved_prefix_not_writable_or_readable_publicly() {
        let (_d, s) = store();
        assert!(s.set("_last_vault", "/etc").is_err());
        s.set_internal(LAST_VAULT_KEY, "/v").unwrap();
        assert!(s.get("_last_vault").is_err());
        assert_eq!(s.get_internal(LAST_VAULT_KEY).as_deref(), Some("/v"));
    }

    #[cfg(unix)]
    #[test]
    fn kv_file_mode_is_0600() {
        use std::os::unix::fs::PermissionsExt;
        let (d, s) = store();
        s.set("k", "v").unwrap();
        let m = std::fs::metadata(d.path().join("state.json")).unwrap().permissions().mode();
        assert_eq!(m & 0o777, 0o600);
    }

    #[test]
    fn kv_corrupt_file_starts_empty() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("state.json"), b"not json").unwrap();
        let s = KvStore::open(d.path()).unwrap();
        assert_eq!(s.get("k").unwrap(), None);
        s.set("k", "v").unwrap();
    }
}
