//! App-private bookmarks store (NAV-11). One validated JSON document per vault id in the app-data
//! dir (`bookmarks/<vaultId>.json`, mode 0600). Never touches the vault itself. The stored text is
//! kept verbatim, so unknown fields survive a round trip. Bookmark content is never logged.

use crate::error::AppError;
use serde_json::Value;
use std::path::PathBuf;
use vault_fs::VaultRoot;

pub const MAX_BYTES: usize = 1_048_576;
pub const MAX_DEPTH: usize = 8;
pub const MAX_ITEMS: usize = 5_000;
pub const DEFAULT_JSON: &str = r#"{"items":[]}"#;

const BAD: AppError = AppError::Invalid("invalid bookmarks data");

pub struct BookmarksStore {
    dir: PathBuf,
}

fn bad<T>() -> Result<T, AppError> {
    Err(BAD)
}

fn valid_path(p: &str) -> bool {
    !p.is_empty()
        && !p.starts_with('/')
        && !p.starts_with('\\')
        && !p.contains('\0')
        && !p.contains(':')
        && !p.split(['/', '\\']).any(|c| c == "..")
}

fn check_items(items: &Value, depth: usize, count: &mut usize) -> Result<(), AppError> {
    if depth > MAX_DEPTH {
        return bad();
    }
    let Some(arr) = items.as_array() else { return bad() };
    for it in arr {
        *count += 1;
        if *count > MAX_ITEMS {
            return bad();
        }
        let Some(o) = it.as_object() else { return bad() };
        if let Some(t) = o.get("title") {
            if !t.is_string() {
                return bad();
            }
        }
        match o.get("type").and_then(Value::as_str) {
            Some("file") => match o.get("path").and_then(Value::as_str) {
                Some(p) if valid_path(p) => {}
                _ => return bad(),
            },
            Some("group") => match o.get("items") {
                Some(sub) => check_items(sub, depth + 1, count)?,
                None => return bad(),
            },
            _ => return bad(),
        }
    }
    Ok(())
}

/// Validates the payload shape and limits. Unknown extra fields are accepted.
pub fn validate(json: &str) -> Result<(), AppError> {
    if json.len() > MAX_BYTES {
        return bad();
    }
    let Ok(v) = serde_json::from_str::<Value>(json) else { return bad() };
    let Some(items) = v.as_object().and_then(|o| o.get("items")) else { return bad() };
    check_items(items, 1, &mut 0)
}

impl BookmarksStore {
    pub fn new(app_data_dir: impl Into<PathBuf>) -> Self {
        Self { dir: app_data_dir.into().join("bookmarks") }
    }

    fn file(&self, root: &VaultRoot) -> PathBuf {
        self.dir.join(format!("{}.json", crate::kv::vault_id(root)))
    }

    pub fn load(&self, root: &VaultRoot) -> Result<String, AppError> {
        match std::fs::read_to_string(self.file(root)) {
            Ok(s) if validate(&s).is_ok() => Ok(s),
            _ => Ok(DEFAULT_JSON.to_string()), // absent or corrupt: never crash on UI state
        }
    }

    pub fn save(&self, root: &VaultRoot, json: &str) -> Result<(), AppError> {
        validate(json)?;
        std::fs::create_dir_all(&self.dir)?;
        let path = self.file(root);
        vault_fs::atomic_write(&path, json.as_bytes()).map_err(AppError::from)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (tempfile::TempDir, tempfile::TempDir, BookmarksStore, VaultRoot) {
        let data = tempfile::tempdir().unwrap();
        let vault = tempfile::tempdir().unwrap();
        let s = BookmarksStore::new(data.path());
        let r = VaultRoot::new(vault.path()).unwrap();
        (data, vault, s, r)
    }

    #[test]
    fn bookmarks_absent_returns_default() {
        let (_d, _v, s, r) = setup();
        assert_eq!(s.load(&r).unwrap(), DEFAULT_JSON);
    }

    #[test]
    fn bookmarks_roundtrip_preserves_unknown_fields() {
        let (_d, _v, s, r) = setup();
        let j = r#"{"items":[{"type":"file","path":"a/b.md","title":"B","ctime":123,"x":{"y":[1]}},{"type":"group","title":"G","items":[{"type":"file","path":"c.md","extra":true}],"collapsed":1}],"version":2}"#;
        s.save(&r, j).unwrap();
        assert_eq!(s.load(&r).unwrap(), j);
    }

    #[test]
    fn bookmarks_rejects_malformed_and_bad_shape() {
        for j in ["not json", "[]", "{}", r#"{"items":{}}"#, r#"{"items":[1]}"#, r#"{"items":[{"type":"url","path":"a"}]}"#, r#"{"items":[{"type":"file"}]}"#, r#"{"items":[{"type":"file","path":"a.md","title":3}]}"#, r#"{"items":[{"type":"group"}]}"#] {
            assert!(validate(j).is_err(), "{j}");
        }
    }

    #[test]
    fn bookmarks_rejects_bad_paths() {
        for p in ["../x.md", "a/../x.md", "/abs.md", "\\\\srv", "a\\..\\b", "c:x.md", "a\0b", ""] {
            let j = serde_json::json!({"items":[{"type":"file","path":p}]}).to_string();
            assert!(validate(&j).is_err(), "{p:?}");
        }
        assert!(validate(r#"{"items":[{"type":"file","path":"a..b/c.md"}]}"#).is_ok());
    }

    #[test]
    fn bookmarks_depth_limit() {
        let nest = |d: usize| {
            let mut v = serde_json::json!([]);
            for _ in 0..d {
                v = serde_json::json!([{"type":"group","items":v}]);
            }
            serde_json::json!({ "items": v }).to_string()
        };
        assert!(validate(&nest(MAX_DEPTH - 1)).is_ok());
        assert!(validate(&nest(MAX_DEPTH + 1)).is_err());
    }

    #[test]
    fn bookmarks_item_count_limit() {
        let mk = |n: usize| serde_json::json!({"items": (0..n).map(|i| serde_json::json!({"type":"file","path":format!("{i}.md")})).collect::<Vec<_>>()}).to_string();
        assert!(validate(&mk(MAX_ITEMS)).is_ok());
        assert!(validate(&mk(MAX_ITEMS + 1)).is_err());
    }

    #[test]
    fn bookmarks_size_limit() {
        let j = format!(r#"{{"items":[],"pad":"{}"}}"#, "x".repeat(MAX_BYTES));
        assert!(validate(&j).is_err());
    }

    #[test]
    fn bookmarks_invalid_save_leaves_file_untouched() {
        let (_d, _v, s, r) = setup();
        let good = r#"{"items":[{"type":"file","path":"a.md"}]}"#;
        s.save(&r, good).unwrap();
        assert!(s.save(&r, r#"{"items":[{"type":"file","path":"../a.md"}]}"#).is_err());
        assert_eq!(s.load(&r).unwrap(), good);
    }

    #[cfg(unix)]
    #[test]
    fn bookmarks_file_mode_is_0600() {
        use std::os::unix::fs::PermissionsExt;
        let (d, _v, s, r) = setup();
        s.save(&r, DEFAULT_JSON).unwrap();
        let p = d.path().join("bookmarks").join(format!("{}.json", crate::kv::vault_id(&r)));
        assert_eq!(std::fs::metadata(p).unwrap().permissions().mode() & 0o777, 0o600);
    }

    #[test]
    fn bookmarks_never_write_into_vault() {
        let (_d, v, s, r) = setup();
        std::fs::write(v.path().join("n.md"), "x").unwrap();
        let list = || {
            let mut n: Vec<_> = std::fs::read_dir(v.path()).unwrap().map(|e| e.unwrap().file_name()).collect();
            n.sort();
            n
        };
        let before = list();
        s.save(&r, r#"{"items":[{"type":"file","path":"n.md"}]}"#).unwrap();
        s.load(&r).unwrap();
        assert_eq!(list(), before);
    }

    #[test]
    fn bookmarks_keyed_per_vault() {
        let (_d, _v, s, r) = setup();
        let other = tempfile::tempdir().unwrap();
        let r2 = VaultRoot::new(other.path()).unwrap();
        s.save(&r, r#"{"items":[{"type":"file","path":"a.md"}]}"#).unwrap();
        assert_eq!(s.load(&r2).unwrap(), DEFAULT_JSON);
    }
}
