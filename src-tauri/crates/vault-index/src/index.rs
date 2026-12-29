//! Whole-vault index: per-note metadata, resolvedLinks / unresolvedLinks / backlinks, and incremental
//! deltas. A changed file only re-resolves the sources that mention it (via `mentions`), never a rescan.
use crate::resolve::{linkpath_of, resolve_linkpath, FileSet};
use crate::{scan_note, CachedMetadata};
use rayon::prelude::*;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::time::UNIX_EPOCH;
use vault_fs::{EntryKind, VaultError, VaultPath, VaultRoot};

/// Notes larger than this are indexed as files but not scanned (T-01-37).
pub const MAX_SCAN_BYTES: u64 = 5 * 1024 * 1024;

type Scanned = (FileInfo, Option<CachedMetadata>);

pub type CountMap = BTreeMap<String, u32>;

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Delta {
    pub upserts: Vec<(String, CachedMetadata)>,
    pub removes: Vec<String>,
    /// Only sources whose resolution changed; `None` means the source was removed.
    pub resolved: BTreeMap<String, Option<CountMap>>,
    pub unresolved: BTreeMap<String, Option<CountMap>>,
}

impl Delta {
    pub fn touched_sources(&self) -> usize {
        self.resolved
            .keys()
            .chain(self.unresolved.keys())
            .collect::<HashSet<_>>()
            .len()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TagInfo {
    /// First-seen display form, with leading `#`.
    pub tag: String,
    pub count: usize,
    pub files: BTreeSet<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileInfo {
    pub mtime_ms: i64,
    pub size: u64,
}

#[derive(Default)]
pub struct Index {
    files: FileSet,
    info: HashMap<String, FileInfo>,
    meta: HashMap<String, CachedMetadata>,
    resolved: HashMap<String, CountMap>,
    unresolved: HashMap<String, CountMap>,
    reverse: HashMap<String, HashSet<String>>,
    /// lowercase linkpath -> sources containing a link with that path (resolved or not)
    mentions: HashMap<String, HashSet<String>>,
}

fn is_md(path: &str) -> bool {
    path.len() > 3 && path[path.len() - 3..].eq_ignore_ascii_case(".md")
}

fn hidden(path: &str) -> bool {
    path.split('/').any(|c| c.starts_with('.'))
}

fn mention_keys(meta: &CachedMetadata) -> HashSet<String> {
    meta.links
        .iter()
        .chain(&meta.embeds)
        .map(|l| linkpath_of(&l.link).to_lowercase())
        .filter(|k| !k.is_empty())
        .collect()
}

fn compute(files: &FileSet, src: &str, meta: &CachedMetadata) -> (CountMap, CountMap) {
    let mut resolved = CountMap::new();
    let mut unresolved = CountMap::new();
    for l in meta.links.iter().chain(&meta.embeds) {
        match resolve_linkpath(files, &l.link, src) {
            Some(dest) => *resolved.entry(dest).or_default() += 1,
            None => {
                *unresolved
                    .entry(linkpath_of(&l.link).to_string())
                    .or_default() += 1
            }
        }
    }
    (resolved, unresolved)
}

fn file_info(md: &std::fs::Metadata) -> FileInfo {
    let mtime_ms = md
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as i64);
    FileInfo {
        mtime_ms,
        size: md.len(),
    }
}

/// Read and scan one markdown file through `vault_fs` (deny-list enforced). `Ok(None)` = skipped
/// (oversized or not UTF-8 text).
fn scan_file(root: &VaultRoot, rel: &str) -> Result<Scanned, VaultError> {
    let vp = VaultPath::parse(rel)?;
    let abs = root.resolve(&vp)?;
    let md = std::fs::metadata(&abs)?;
    let info = file_info(&md);
    if md.len() > MAX_SCAN_BYTES {
        return Ok((info, None));
    }
    match vault_fs::read_note(root, &vp) {
        Ok(n) => Ok((info, Some(scan_note(&n.text)))),
        Err(VaultError::NotText) => Ok((info, None)),
        Err(e) => Err(e),
    }
}

impl Index {
    pub fn new() -> Self {
        Self::default()
    }

    /// Scan every markdown file in the vault in parallel. Read-only.
    pub fn from_scan(root: &VaultRoot) -> Result<Index, VaultError> {
        let entries: Vec<_> = vault_fs::list(root)?
            .into_iter()
            .filter(|e| !hidden(&e.path))
            .collect();
        let scanned: Vec<(String, Option<Scanned>)> = entries
            .par_iter()
            .map(|e| {
                if e.kind == EntryKind::Md {
                    (e.path.clone(), scan_file(root, &e.path).ok())
                } else {
                    (e.path.clone(), None)
                }
            })
            .collect();
        let mut idx = Index::new();
        for e in &entries {
            idx.files.insert(e.path.clone());
        }
        for (path, res) in scanned {
            if let Some((info, meta)) = res {
                idx.info.insert(path.clone(), info);
                if let Some(m) = meta {
                    idx.meta.insert(path, m);
                }
            }
        }
        let computed: Vec<(String, CountMap, CountMap)> = idx
            .meta
            .par_iter()
            .map(|(src, m)| {
                let (r, u) = compute(&idx.files, src, m);
                (src.clone(), r, u)
            })
            .collect();
        for (src, r, u) in computed {
            for dest in r.keys() {
                idx.reverse
                    .entry(dest.clone())
                    .or_default()
                    .insert(src.clone());
            }
            if !r.is_empty() {
                idx.resolved.insert(src.clone(), r);
            }
            if !u.is_empty() {
                idx.unresolved.insert(src, u);
            }
        }
        let keys: Vec<(String, HashSet<String>)> = idx
            .meta
            .iter()
            .map(|(s, m)| (s.clone(), mention_keys(m)))
            .collect();
        for (src, ks) in keys {
            for k in ks {
                idx.mentions.entry(k).or_default().insert(src.clone());
            }
        }
        Ok(idx)
    }

    /// Re-read one path from disk: upsert if present, remove if gone.
    pub fn rescan_one(&mut self, root: &VaultRoot, rel: &str) -> Result<Delta, VaultError> {
        let vp = VaultPath::parse(rel)?;
        let abs = root.resolve(&vp);
        let exists = abs.as_ref().map(|p| p.is_file()).unwrap_or(false);
        if !exists {
            return Ok(self.remove(rel));
        }
        if is_md(rel) {
            let (info, meta) = scan_file(root, rel)?;
            Ok(self.upsert(rel, info.mtime_ms, info.size, meta))
        } else {
            let md = std::fs::metadata(abs?)?;
            let info = file_info(&md);
            Ok(self.upsert(rel, info.mtime_ms, info.size, None))
        }
    }

    pub fn files(&self) -> &FileSet {
        &self.files
    }
    pub fn metadata(&self, path: &str) -> Option<&CachedMetadata> {
        self.meta.get(path)
    }
    pub fn file_info(&self, path: &str) -> Option<FileInfo> {
        self.info.get(path).copied()
    }
    pub fn note_count(&self) -> usize {
        self.meta.len()
    }
    pub fn resolved_links(&self) -> &HashMap<String, CountMap> {
        &self.resolved
    }
    pub fn unresolved_links(&self) -> &HashMap<String, CountMap> {
        &self.unresolved
    }

    /// Inverse of `resolved`: source -> link count for links pointing at `path`.
    pub fn backlinks(&self, path: &str) -> BTreeMap<String, u32> {
        let mut out = BTreeMap::new();
        if let Some(srcs) = self.reverse.get(path) {
            for s in srcs {
                if let Some(n) = self.resolved.get(s).and_then(|m| m.get(path)) {
                    out.insert(s.clone(), *n);
                }
            }
        }
        out
    }

    /// Tag aggregation: case-insensitive key, first-seen (path-sorted) display case.
    pub fn tags(&self) -> BTreeMap<String, TagInfo> {
        let mut paths: Vec<&String> = self.meta.keys().collect();
        paths.sort();
        let mut out: BTreeMap<String, TagInfo> = BTreeMap::new();
        for p in paths {
            let m = &self.meta[p];
            let names = m
                .tags
                .iter()
                .map(|t| t.tag.clone())
                .chain(m.frontmatter_tags.iter().map(|t| format!("#{t}")));
            for name in names {
                let e = out.entry(name.to_lowercase()).or_insert_with(|| TagInfo {
                    tag: name.clone(),
                    count: 0,
                    files: BTreeSet::new(),
                });
                e.count += 1;
                e.files.insert(p.clone());
            }
        }
        out
    }

    pub fn upsert(
        &mut self,
        path: &str,
        mtime_ms: i64,
        size: u64,
        metadata: Option<CachedMetadata>,
    ) -> Delta {
        let mut delta = Delta::default();
        let is_new = !self.files.contains(path);
        if is_new {
            self.files.insert(path.to_string());
        }
        self.info
            .insert(path.to_string(), FileInfo { mtime_ms, size });
        let mut affected: BTreeSet<String> = BTreeSet::new();
        if let Some(meta) = metadata {
            if let Some(old) = self.meta.get(path) {
                for k in mention_keys(old) {
                    if let Some(set) = self.mentions.get_mut(&k) {
                        set.remove(path);
                    }
                }
            }
            for k in mention_keys(&meta) {
                self.mentions.entry(k).or_default().insert(path.to_string());
            }
            delta.upserts.push((path.to_string(), meta.clone()));
            self.meta.insert(path.to_string(), meta);
            affected.insert(path.to_string());
        }
        if is_new {
            affected.extend(self.sources_mentioning(path));
        }
        self.reresolve(&affected, &mut delta);
        delta
    }

    pub fn remove(&mut self, path: &str) -> Delta {
        let mut delta = Delta::default();
        if !self.files.contains(path) {
            return delta;
        }
        let mut affected: BTreeSet<String> = self.sources_mentioning(path);
        self.files.remove(path);
        self.info.remove(path);
        delta.removes.push(path.to_string());
        if let Some(old) = self.meta.remove(path) {
            for k in mention_keys(&old) {
                if let Some(set) = self.mentions.get_mut(&k) {
                    set.remove(path);
                }
            }
            if let Some(old_r) = self.resolved.remove(path) {
                for dest in old_r.keys() {
                    if let Some(s) = self.reverse.get_mut(dest) {
                        s.remove(path);
                    }
                }
            }
            self.unresolved.remove(path);
            delta.resolved.insert(path.to_string(), None);
            delta.unresolved.insert(path.to_string(), None);
        }
        self.reverse.remove(path);
        affected.remove(path);
        self.reresolve(&affected, &mut delta);
        delta
    }

    fn sources_mentioning(&self, path: &str) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        for k in FileSet::candidate_keys(path) {
            if let Some(set) = self.mentions.get(&k) {
                out.extend(set.iter().cloned());
            }
        }
        out
    }

    fn reresolve(&mut self, sources: &BTreeSet<String>, delta: &mut Delta) {
        for src in sources {
            let Some(meta) = self.meta.get(src) else {
                continue;
            };
            let (new_r, new_u) = compute(&self.files, src, meta);
            let old_r = self.resolved.get(src).cloned().unwrap_or_default();
            let old_u = self.unresolved.get(src).cloned().unwrap_or_default();
            if new_r != old_r {
                for dest in old_r.keys().filter(|d| !new_r.contains_key(*d)) {
                    if let Some(s) = self.reverse.get_mut(dest) {
                        s.remove(src);
                    }
                }
                for dest in new_r.keys() {
                    self.reverse
                        .entry(dest.clone())
                        .or_default()
                        .insert(src.clone());
                }
                delta.resolved.insert(src.clone(), Some(new_r.clone()));
                if new_r.is_empty() {
                    self.resolved.remove(src);
                } else {
                    self.resolved.insert(src.clone(), new_r);
                }
            }
            if new_u != old_u {
                delta.unresolved.insert(src.clone(), Some(new_u.clone()));
                if new_u.is_empty() {
                    self.unresolved.remove(src);
                } else {
                    self.unresolved.insert(src.clone(), new_u);
                }
            }
        }
    }
}
