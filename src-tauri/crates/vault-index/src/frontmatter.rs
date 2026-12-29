//! Frontmatter detection (SPEC g) and read-only YAML parsing. YAML is never serialised back.
use serde_json::Value as Json;
use serde_yaml_ng::Value as Yaml;

pub struct FrontmatterBlock {
    /// Byte offset of the opening fence.
    pub start: usize,
    /// Byte offset just past the closing fence text (excludes the line break).
    pub end: usize,
    /// Byte offset where the rest of the document starts (after the closing fence line break).
    pub rest: usize,
    pub content: (usize, usize),
}

fn strip_cr(s: &str) -> &str {
    s.strip_suffix('\r').unwrap_or(s)
}

/// `from` is the byte offset after an optional BOM.
pub fn detect(text: &str, from: usize) -> Option<FrontmatterBlock> {
    let first_end = text[from..].find('\n').map(|i| from + i)?;
    if strip_cr(&text[from..first_end]) != "---" {
        return None;
    }
    let content_from = first_end + 1;
    let mut ls = content_from;
    while ls <= text.len() {
        let (le, next) = match text[ls..].find('\n') {
            Some(i) => (ls + i, ls + i + 1),
            None => (text.len(), text.len() + 1),
        };
        let line = strip_cr(&text[ls..le]);
        if line == "---" || line == "..." {
            let mut cto = ls;
            if cto > content_from {
                cto -= 1;
                if cto > content_from && text.as_bytes()[cto - 1] == b'\r' {
                    cto -= 1;
                }
            }
            return Some(FrontmatterBlock {
                start: from,
                end: ls + line.len(),
                rest: next.min(text.len()),
                content: (content_from, cto),
            });
        }
        ls = next;
    }
    None
}

fn key_string(k: &Yaml) -> String {
    match k {
        Yaml::String(s) => s.clone(),
        Yaml::Null => "null".to_string(),
        Yaml::Bool(b) => b.to_string(),
        Yaml::Number(n) => n.to_string(),
        other => serde_yaml_ng::to_string(other)
            .unwrap_or_default()
            .trim()
            .to_string(),
    }
}

fn to_json(v: Yaml) -> Json {
    match v {
        Yaml::Null => Json::Null,
        Yaml::Bool(b) => Json::Bool(b),
        Yaml::Number(n) => {
            if let Some(i) = n.as_i64() {
                Json::from(i)
            } else if let Some(u) = n.as_u64() {
                Json::from(u)
            } else {
                n.as_f64()
                    .and_then(serde_json::Number::from_f64)
                    .map(Json::Number)
                    .unwrap_or(Json::Null)
            }
        }
        Yaml::String(s) => Json::String(s),
        Yaml::Sequence(seq) => Json::Array(seq.into_iter().map(to_json).collect()),
        Yaml::Mapping(m) => Json::Object(
            m.into_iter()
                .map(|(k, v)| (key_string(&k), to_json(v)))
                .collect(),
        ),
        Yaml::Tagged(t) => to_json(t.value),
    }
}

/// `Ok(object)` or `Err(())` for any YAML error, duplicate key, or non-object document.
pub fn parse(content: &str) -> Result<serde_json::Map<String, Json>, ()> {
    match serde_yaml_ng::from_str::<Yaml>(content) {
        Ok(Yaml::Null) => Ok(serde_json::Map::new()),
        Ok(v) => match to_json(v) {
            Json::Object(m) => Ok(m),
            _ => Err(()),
        },
        Err(_) => Err(()),
    }
}

pub fn tags_of(data: &serde_json::Map<String, Json>) -> Vec<String> {
    let mut out = Vec::new();
    for key in ["tags", "tag"] {
        let items: Vec<String> = match data.get(key) {
            Some(Json::Array(a)) => a
                .iter()
                .filter_map(|x| match x {
                    Json::String(s) => Some(s.clone()),
                    Json::Number(n) => Some(n.to_string()),
                    _ => None,
                })
                .collect(),
            Some(Json::String(s)) => s
                .split(|c: char| c == ',' || c.is_whitespace())
                .map(str::to_string)
                .collect(),
            _ => Vec::new(),
        };
        for item in items {
            let t = item.trim();
            let t = t.strip_prefix('#').unwrap_or(t);
            if !t.is_empty() {
                out.push(t.to_string());
            }
        }
    }
    out
}
