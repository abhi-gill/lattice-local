//! Per-note metadata extraction implementing fixtures/grammar-golden/SPEC.md.
//!
//! pulldown-cmark's offset iterator is used ONLY to find excluded ranges (code, HTML) and headings.
//! Links, embeds, tags and block ids are found by scanning the raw source, never `Event::Text`
//! (pulldown-cmark splits `[` / `]` into separate Text events).
use crate::frontmatter;
use crate::position::LineIndex;
use crate::{BlockCache, CachedMetadata, HeadingCache, LinkCache, Pos, TagCache};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use regex::Regex;
use std::sync::OnceLock;

struct Res {
    wiki: Regex,
    md: Regex,
    scheme: Regex,
    tag_run: Regex,
    tag_blocked: Regex,
}

fn res() -> &'static Res {
    static R: OnceLock<Res> = OnceLock::new();
    R.get_or_init(|| Res {
        wiki: Regex::new(r"(!?)\[\[([^\[\]\r\n]*)\]\]").expect("wiki regex"),
        md: Regex::new(
            r#"(!?)\[([^\[\]\n]*)\]\((<[^<>\n]*>|[^()\s<>]*)(?:[ \t]+(?:"[^"\n]*"|'[^'\n]*'))?\)"#,
        )
        .expect("md regex"),
        scheme: Regex::new(r"^[A-Za-z][A-Za-z0-9+.\-]*:").expect("scheme regex"),
        tag_run: Regex::new(r"^[\p{L}\p{N}_\-/]+").expect("tag regex"),
        tag_blocked: Regex::new(r"^[\p{L}\p{N}_/#&]$").expect("blocked regex"),
    })
}

/// JS `decodeURIComponent`: any malformed sequence leaves the input unchanged.
fn percent_decode(s: &str) -> String {
    if !s.contains('%') {
        return s.to_string();
    }
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = |c: u8| (c as char).to_digit(16);
            match (
                b.get(i + 1).and_then(|c| hex(*c)),
                b.get(i + 2).and_then(|c| hex(*c)),
            ) {
                (Some(h), Some(l)) => {
                    out.push((h * 16 + l) as u8);
                    i += 3;
                }
                _ => return s.to_string(),
            }
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

/// True when the byte at `at` is preceded by an odd number of backslashes.
fn escaped(text: &str, at: usize) -> bool {
    text.as_bytes()[..at]
        .iter()
        .rev()
        .take_while(|b| **b == b'\\')
        .count()
        % 2
        == 1
}

/// Sorted, disjoint byte ranges with point and overlap queries.
struct Ranges(Vec<(usize, usize)>);

impl Ranges {
    fn new(mut v: Vec<(usize, usize)>) -> Self {
        v.sort_unstable();
        let mut out: Vec<(usize, usize)> = Vec::with_capacity(v.len());
        for (f, t) in v {
            match out.last_mut() {
                Some(last) if f <= last.1 => last.1 = last.1.max(t),
                _ => out.push((f, t)),
            }
        }
        Ranges(out)
    }
    fn overlaps(&self, from: usize, to: usize) -> bool {
        let i = self.0.partition_point(|r| r.1 <= from);
        i < self.0.len() && self.0[i].0 < to
    }
    fn contains(&self, p: usize) -> bool {
        self.overlaps(p, p + 1)
    }
}

struct HeadingRaw {
    level: u8,
    from: usize,
    to: usize,
    text: String,
}

fn heading_text_clean(raw: &str) -> String {
    let joined = raw
        .split('\n')
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    joined.trim().to_string()
}

pub fn scan_note(input: &str) -> CachedMetadata {
    let mut out = CachedMetadata::default();
    let li = LineIndex::new(input);
    let pos = |a: usize, b: usize| Pos {
        start: li.loc(a),
        end: li.loc(b),
    };
    let skip = if input.starts_with('\u{feff}') { 3 } else { 0 };

    // 1. frontmatter
    let mut region_start = skip;
    if let Some(fm) = frontmatter::detect(input, skip) {
        out.frontmatter_position = Some(pos(fm.start, fm.end));
        match frontmatter::parse(&input[fm.content.0..fm.content.1]) {
            Ok(map) => {
                out.frontmatter_tags = frontmatter::tags_of(&map);
                out.frontmatter = Some(serde_json::Value::Object(map));
            }
            Err(()) => out.frontmatter_error = true,
        }
        region_start = fm.rest;
    }
    let region = &input[region_start..];
    let base = region_start;
    let r = res();

    // 2. excluded ranges + headings from the parser (offset iterator)
    let mut excluded: Vec<(usize, usize)> = Vec::new();
    let mut headings: Vec<HeadingRaw> = Vec::new();
    let opts = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let mut cur: Option<HeadingRaw> = None;
    let mut skip_depth = 0usize; // inside a Link/Image within a heading: raw slice already appended
    for (ev, range) in Parser::new_ext(region, opts).into_offset_iter() {
        let (f, t) = (base + range.start, base + range.end);
        match ev {
            Event::Start(Tag::CodeBlock(_)) | Event::Start(Tag::HtmlBlock) => excluded.push((f, t)),
            Event::Code(_) => {
                excluded.push((f, t));
                if let (Some(h), 0) = (cur.as_mut(), skip_depth) {
                    h.text.push_str(input[f..t].trim_matches('`'));
                }
            }
            Event::Html(_) | Event::InlineHtml(_) => excluded.push((f, t)),
            Event::Start(Tag::Heading { level, .. }) => {
                cur = Some(HeadingRaw {
                    level: level as u8,
                    from: f,
                    to: t,
                    text: String::new(),
                });
            }
            Event::End(TagEnd::Heading(_)) => {
                if let Some(h) = cur.take() {
                    headings.push(h);
                }
            }
            Event::Start(Tag::Link { .. }) | Event::Start(Tag::Image { .. }) if cur.is_some() => {
                if skip_depth == 0 {
                    if let Some(h) = cur.as_mut() {
                        h.text.push_str(&input[f..t]);
                    }
                }
                skip_depth += 1;
            }
            Event::End(TagEnd::Link) | Event::End(TagEnd::Image) if skip_depth > 0 => {
                skip_depth -= 1
            }
            Event::Text(_) if skip_depth == 0 => {
                // heading text only
                if let Some(h) = cur.as_mut() {
                    h.text.push_str(&input[f..t]);
                }
            }
            Event::SoftBreak | Event::HardBreak if skip_depth == 0 => {
                if let Some(h) = cur.as_mut() {
                    h.text.push('\n');
                }
            }
            _ => {}
        }
    }
    let excluded = Ranges::new(excluded);

    for h in headings {
        let mut e = h.to;
        let bytes = input.as_bytes();
        while e > h.from && (bytes[e - 1] == b'\n' || bytes[e - 1] == b'\r') {
            e -= 1;
        }
        let mut le = input[e..].find('\n').map_or(input.len(), |i| e + i);
        if le > h.from && bytes[le - 1] == b'\r' {
            le -= 1;
        }
        let text = heading_text_clean(&strip_highlight(&h.text));
        out.headings.push(HeadingCache {
            heading: text,
            level: h.level,
            position: pos(h.from, le),
        });
    }

    // 3. links / embeds (raw source)
    let mut entries: Vec<(usize, bool, LinkCache)> = Vec::new();
    let mut interior: Vec<(usize, usize)> = Vec::new();
    for m in r.wiki.captures_iter(region) {
        let whole = m.get(0).expect("whole");
        let (f, t) = (base + whole.start(), base + whole.end());
        if escaped(input, f) || excluded.overlaps(f, t) {
            continue;
        }
        let embed = !m[1].is_empty();
        let body = &m[2];
        let (target, alias) = match body.find('|') {
            Some(i) => {
                let tgt = &body[..i];
                let tgt = tgt.strip_suffix('\\').unwrap_or(tgt);
                (
                    tgt,
                    if i + 1 < body.len() {
                        Some(&body[i + 1..])
                    } else {
                        None
                    },
                )
            }
            None => (body, None),
        };
        if target.trim().is_empty() {
            continue;
        }
        interior.push((f, t));
        entries.push((
            f,
            embed,
            LinkCache {
                link: target.to_string(),
                original: input[f..t].to_string(),
                display_text: alias.unwrap_or(target).to_string(),
                position: pos(f, t),
            },
        ));
    }
    for m in r.md.captures_iter(region) {
        let whole = m.get(0).expect("whole");
        let (f, t) = (base + whole.start(), base + whole.end());
        if escaped(input, f) || excluded.overlaps(f, t) {
            continue;
        }
        let dest = m.get(3).expect("dest");
        interior.push((base + dest.start(), base + dest.end()));
        let mut raw = dest.as_str();
        if raw.starts_with('<') && raw.ends_with('>') && raw.len() >= 2 {
            raw = &raw[1..raw.len() - 1];
        }
        if raw.is_empty() || r.scheme.is_match(raw) || raw.starts_with("//") {
            continue;
        }
        entries.push((
            f,
            !m[1].is_empty(),
            LinkCache {
                link: percent_decode(raw),
                original: input[f..t].to_string(),
                display_text: m[2].to_string(),
                position: pos(f, t),
            },
        ));
    }
    entries.sort_by_key(|e| e.0);
    for (_, embed, l) in entries {
        if embed {
            out.embeds.push(l);
        } else {
            out.links.push(l);
        }
    }

    // 4. tags
    let mut tag_skip = excluded.0.clone();
    tag_skip.extend(interior);
    let skip_ranges = Ranges::new(tag_skip);
    for (i, b) in region.bytes().enumerate() {
        if b != b'#' {
            continue;
        }
        let at = base + i;
        if skip_ranges.contains(at) {
            continue;
        }
        if i > 0 {
            if let Some(prev) = region[..i].chars().next_back() {
                let mut buf = [0u8; 4];
                if r.tag_blocked.is_match(prev.encode_utf8(&mut buf)) {
                    continue;
                }
            }
        }
        let Some(m) = r.tag_run.find(&region[i + 1..]) else {
            continue;
        };
        if !m.as_str().chars().any(|c| !is_number(c)) {
            continue;
        }
        let end = at + 1 + m.end();
        out.tags.push(TagCache {
            tag: input[at..end].to_string(),
            position: pos(at, end),
        });
    }

    // 5. block ids
    let mut ls = base;
    for line in input[base..].split_inclusive('\n') {
        let le = ls + line.len();
        let trimmed = line.trim_end();
        if let Some(caret) = trimmed.rfind('^') {
            let id = &trimmed[caret + 1..];
            let prev_ok = caret == 0
                || trimmed[..caret]
                    .chars()
                    .next_back()
                    .is_some_and(char::is_whitespace);
            if prev_ok
                && !id.is_empty()
                && id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
            {
                let from = ls + caret;
                if !excluded.contains(from) {
                    out.blocks.push(BlockCache {
                        id: id.to_string(),
                        position: pos(from, from + 1 + id.len()),
                    });
                }
            }
        }
        ls = le;
    }
    out
}

/// `\p{N}` approximation: Unicode numeric (Nd, Nl, No).
fn is_number(c: char) -> bool {
    c.is_numeric()
}

fn strip_highlight(s: &str) -> String {
    // `==x==` highlight delimiters are dropped like emphasis marks (SPEC e).
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find("==") {
        match rest[i + 2..].find("==") {
            Some(j) if j > 0 => {
                out.push_str(&rest[..i]);
                out.push_str(&rest[i + 2..i + 2 + j]);
                rest = &rest[i + 2 + j + 2..];
            }
            _ => break,
        }
    }
    out.push_str(rest);
    out
}
