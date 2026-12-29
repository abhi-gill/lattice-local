//! Link resolution (SPEC h): full path, then basename, closest-to-source tie-break.
use std::collections::{BTreeSet, HashMap};

fn is_md(path: &str) -> bool {
    path.len() > 3 && path[path.len() - 3..].eq_ignore_ascii_case(".md")
}

fn basename(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Lowercase note stem for a markdown path (name without `.md`).
fn stem_lower(path: &str) -> String {
    let b = basename(path);
    b[..b.len() - 3].to_lowercase()
}

/// All files in the vault (notes and attachments).
#[derive(Debug, Default, Clone)]
pub struct FileSet {
    full: HashMap<String, String>,
    notes: HashMap<String, BTreeSet<String>>,
    others: HashMap<String, BTreeSet<String>>,
}

impl FileSet {
    pub fn new(paths: impl IntoIterator<Item = String>) -> Self {
        let mut s = FileSet::default();
        for p in paths {
            s.insert(p);
        }
        s
    }

    pub fn insert(&mut self, path: String) {
        self.full.insert(path.to_lowercase(), path.clone());
        if is_md(&path) {
            self.notes
                .entry(stem_lower(&path))
                .or_default()
                .insert(path);
        } else {
            self.others
                .entry(basename(&path).to_lowercase())
                .or_default()
                .insert(path);
        }
    }

    pub fn remove(&mut self, path: &str) {
        self.full.remove(&path.to_lowercase());
        let (map, key) = if is_md(path) {
            (&mut self.notes, stem_lower(path))
        } else {
            (&mut self.others, basename(path).to_lowercase())
        };
        if let Some(set) = map.get_mut(&key) {
            set.remove(path);
            if set.is_empty() {
                map.remove(&key);
            }
        }
    }

    pub fn contains(&self, path: &str) -> bool {
        self.full
            .get(&path.to_lowercase())
            .is_some_and(|p| p == path)
    }

    pub fn len(&self) -> usize {
        self.full.len()
    }

    pub fn is_empty(&self) -> bool {
        self.full.is_empty()
    }

    pub fn paths(&self) -> impl Iterator<Item = &String> {
        self.full.values()
    }

    /// Lowercase link-text keys that could newly resolve to (or stop resolving to) `path`.
    pub fn candidate_keys(path: &str) -> Vec<String> {
        let lower = path.to_lowercase();
        let mut keys = vec![lower.clone(), basename(&lower).to_string()];
        if is_md(path) {
            keys.push(lower[..lower.len() - 3].to_string());
            let b = basename(&lower);
            keys.push(b[..b.len() - 3].to_string());
        }
        keys.sort();
        keys.dedup();
        keys
    }
}

/// Strip the `#subpath` part and trim.
pub fn linkpath_of(link: &str) -> &str {
    link.split('#').next().unwrap_or("").trim()
}

fn shared_prefix(a: &[&str], b: &[&str]) -> usize {
    a.iter()
        .zip(b)
        .take_while(|(x, y)| x.eq_ignore_ascii_case(y))
        .count()
}

fn closest<'a>(cands: impl Iterator<Item = &'a String>, source: &str) -> Option<String> {
    let src_folder: Vec<&str> = {
        let mut v: Vec<&str> = source.split('/').collect();
        v.pop();
        v
    };
    cands
        .min_by(|a, b| {
            let score = |p: &String| {
                let mut v: Vec<&str> = p.split('/').collect();
                v.pop();
                shared_prefix(&src_folder, &v)
            };
            score(b)
                .cmp(&score(a))
                .then(a.chars().count().cmp(&b.chars().count()))
                .then(a.cmp(b))
        })
        .cloned()
}

/// `getFirstLinkpathDest`: the vault path `linkpath` resolves to from `source`, if any.
/// An empty path (`#Heading`) resolves to the source itself.
pub fn resolve_linkpath(files: &FileSet, linkpath: &str, source: &str) -> Option<String> {
    let lp = linkpath_of(linkpath);
    if lp.is_empty() {
        return Some(source.to_string());
    }
    let l = lp.to_lowercase();
    if let Some(p) = files.full.get(&l) {
        return Some(p.clone());
    }
    if !l.ends_with(".md") {
        if let Some(p) = files.full.get(&format!("{l}.md")) {
            return Some(p.clone());
        }
    }
    if l.contains('/') {
        // Obsidian also matches a trailing path suffix; same tie-break.
        let suffixes = [format!("/{l}"), format!("/{l}.md")];
        let cands: Vec<&String> = files
            .full
            .iter()
            .filter(|(k, _)| suffixes.iter().any(|s| k.ends_with(s.as_str())))
            .map(|(_, v)| v)
            .collect();
        return closest(cands.into_iter(), source);
    }
    let note_key = l.strip_suffix(".md").unwrap_or(&l);
    if let Some(set) = files.notes.get(note_key) {
        return closest(set.iter(), source);
    }
    if let Some(set) = files.others.get(&l) {
        return closest(set.iter(), source);
    }
    None
}
