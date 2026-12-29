//! Obsidian `userIgnoreFilters` from `.obsidian/app.json`: entries are path prefixes, and entries
//! wrapped in `/.../` are regular expressions. Invalid entries are ignored.

use regex::{Regex, RegexBuilder};
use vault_fs::{check_allowed_resolved, Access, VaultPath, VaultRoot};

const MAX_APP_JSON_BYTES: u64 = 1_000_000;
const MAX_FILTERS: usize = 256;

#[derive(Debug, Default)]
pub struct IgnoreFilters {
    prefixes: Vec<String>,
    regexes: Vec<Regex>,
}

impl IgnoreFilters {
    pub fn none() -> Self {
        Self::default()
    }

    pub fn from_app_json(json: &str) -> Self {
        let mut out = Self::default();
        let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else { return out };
        let Some(list) = v.get("userIgnoreFilters").and_then(|f| f.as_array()) else { return out };
        for entry in list.iter().filter_map(|e| e.as_str()).take(MAX_FILTERS) {
            if entry.len() >= 3 && entry.starts_with('/') && entry.ends_with('/') {
                if let Ok(re) = RegexBuilder::new(&entry[1..entry.len() - 1]).size_limit(1_000_000).build() {
                    out.regexes.push(re);
                }
            } else {
                let p = entry.trim_start_matches('/');
                if !p.is_empty() {
                    out.prefixes.push(p.to_string());
                }
            }
        }
        out
    }

    /// Reads `.obsidian/app.json` through the vault-fs deny-list checks; any failure means no filters.
    pub fn load(root: &VaultRoot) -> Self {
        let Ok(rel) = VaultPath::parse(".obsidian/app.json") else { return Self::none() };
        let Ok(abs) = root.resolve(&rel) else { return Self::none() };
        if check_allowed_resolved(root, &abs, Access::Read).is_err() {
            return Self::none();
        }
        match std::fs::metadata(&abs) {
            Ok(m) if m.is_file() && m.len() <= MAX_APP_JSON_BYTES => {}
            _ => return Self::none(),
        }
        std::fs::read_to_string(&abs).map(|s| Self::from_app_json(&s)).unwrap_or_default()
    }

    pub fn is_ignored(&self, rel: &str) -> bool {
        self.prefixes.iter().any(|p| rel.starts_with(p.as_str())) || self.regexes.iter().any(|r| r.is_match(rel))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefixes_and_regexes() {
        let f = IgnoreFilters::from_app_json(r#"{"userIgnoreFilters":["Templates/","/\\.tmp\\.md$/","","/(/"]}"#);
        assert!(f.is_ignored("Templates/a.md"));
        assert!(f.is_ignored("x/y.tmp.md"));
        assert!(!f.is_ignored("Notes/a.md"));
    }

    #[test]
    fn garbage_json_means_no_filters() {
        assert!(!IgnoreFilters::from_app_json("not json").is_ignored("a.md"));
        assert!(!IgnoreFilters::from_app_json(r#"{"userIgnoreFilters":5}"#).is_ignored("a.md"));
    }
}
