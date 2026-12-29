//! Log redaction. Layered: exact-value registry first, then pattern scrub.
//!
//! A9 resolution: `RedactingWriter` buffers bytes until a newline so a value is
//! never split across a scrub boundary; any trailing partial line is scrubbed
//! and written on `flush`/drop.

use regex::Regex;
use std::collections::HashSet;
use std::io::Write;
use std::sync::{Arc, OnceLock, RwLock};

pub const REDACTED: &str = "[REDACTED]";
const MIN_LEN: usize = 6;

/// Set of exact secret values to scrub from any output.
#[derive(Clone, Default)]
pub struct Registry(Arc<RwLock<HashSet<String>>>);

impl Registry {
    pub fn new() -> Self {
        Self::default()
    }
    /// Values shorter than 6 chars are ignored to avoid mangling logs.
    pub fn register(&self, value: &str) {
        if value.len() >= MIN_LEN {
            self.0.write().unwrap_or_else(|p| p.into_inner()).insert(value.to_string());
        }
    }
    pub fn unregister(&self, value: &str) {
        self.0.write().unwrap_or_else(|p| p.into_inner()).remove(value);
    }
    fn snapshot(&self) -> Vec<String> {
        let mut v: Vec<String> =
            self.0.read().unwrap_or_else(|p| p.into_inner()).iter().cloned().collect();
        v.sort_by_key(|s| std::cmp::Reverse(s.len()));
        v
    }
}

impl std::fmt::Debug for Registry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Registry(..)")
    }
}

fn patterns() -> &'static [(Regex, &'static str)] {
    static P: OnceLock<Vec<(Regex, &'static str)>> = OnceLock::new();
    P.get_or_init(|| {
        vec![
            (Regex::new(r"(?i)authorization:\s*\S+(\s+\S+)?").unwrap(), "Authorization: [REDACTED]"),
            (Regex::new(r"(?i)bearer\s+[A-Za-z0-9._~+/-]+=*").unwrap(), "Bearer [REDACTED]"),
            (Regex::new(r"eyJ[\w-]+\.[\w-]+\.[\w-]+").unwrap(), REDACTED),
            (
                Regex::new(r#"(?i)(token|secret|password|api[_-]?key)(["']?\s*[:=]\s*["']?)[^\s"',}]+"#)
                    .unwrap(),
                "$1$2[REDACTED]",
            ),
        ]
    })
}

/// Scrub a string: exact registered values (longest first), then patterns.
pub fn scrub(line: &str, registry: &Registry) -> String {
    let mut out = line.to_string();
    for v in registry.snapshot() {
        out = out.replace(&v, REDACTED);
    }
    for (re, rep) in patterns() {
        out = re.replace_all(&out, *rep).into_owned();
    }
    out
}

/// Line-buffering scrubbing writer.
pub struct RedactingWriter<W: Write> {
    inner: W,
    registry: Registry,
    buf: Vec<u8>,
}

impl<W: Write> RedactingWriter<W> {
    pub fn new(inner: W, registry: Registry) -> Self {
        Self { inner, registry, buf: Vec::new() }
    }
    fn emit(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        let s = String::from_utf8_lossy(bytes);
        self.inner.write_all(scrub(&s, &self.registry).as_bytes())
    }
    fn drain_partial(&mut self) -> std::io::Result<()> {
        if !self.buf.is_empty() {
            let b = std::mem::take(&mut self.buf);
            self.emit(&b)?;
        }
        Ok(())
    }
}

impl<W: Write> Write for RedactingWriter<W> {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        self.buf.extend_from_slice(data);
        while let Some(pos) = self.buf.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = self.buf.drain(..=pos).collect();
            self.emit(&line)?;
        }
        Ok(data.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.drain_partial()?;
        self.inner.flush()
    }
}

impl<W: Write> Drop for RedactingWriter<W> {
    fn drop(&mut self) {
        let _ = self.flush();
    }
}

/// `tracing-subscriber` MakeWriter that wraps each inner writer in a scrubber.
#[derive(Clone)]
pub struct RedactingMakeWriter<M> {
    make: M,
    registry: Registry,
}

impl<M> RedactingMakeWriter<M> {
    pub fn new(make: M, registry: Registry) -> Self {
        Self { make, registry }
    }
}

impl<'a, M> tracing_subscriber::fmt::MakeWriter<'a> for RedactingMakeWriter<M>
where
    M: tracing_subscriber::fmt::MakeWriter<'a>,
{
    type Writer = RedactingWriter<M::Writer>;
    fn make_writer(&'a self) -> Self::Writer {
        RedactingWriter::new(self.make.make_writer(), self.registry.clone())
    }
}

/// Install a panic hook that scrubs the message, then routes it through
/// `tracing::error!` (and so the redacting writer) and scrubbed stderr.
/// The default (unscrubbed) hook is replaced, not chained.
pub fn install_panic_hook(registry: Registry) {
    std::panic::set_hook(Box::new(move |info| {
        let raw = info.to_string();
        let msg = scrub(&raw, &registry);
        tracing::error!("panic: {}", msg);
        let _ = writeln!(std::io::stderr(), "panic: {msg}");
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_value_twice_and_json() {
        let r = Registry::new();
        r.register("lat_canary_SECRET_123");
        let s = scrub(r#"a lat_canary_SECRET_123 b {"k":"lat_canary_SECRET_123"}"#, &r);
        assert!(!s.contains("lat_canary"));
        assert_eq!(s.matches(REDACTED).count(), 2);
    }

    #[test]
    fn patterns_scrubbed() {
        let r = Registry::new();
        for (input, leaked) in [
            ("Authorization: Bearer abc.def", "abc.def"),
            ("got Bearer xyz== here", "xyz"),
            ("jwt eyJhbGciOi.eyJzdWIi.sig_nature-1", "eyJhbGciOi"),
            ("api_key=sk-123", "sk-123"),
            (r#"{"token": "abcdef"}"#, "abcdef"),
            ("password: hunter2", "hunter2"),
        ] {
            let s = scrub(input, &r);
            assert!(!s.contains(leaked), "{input} -> {s}");
        }
    }

    #[test]
    fn ordinary_lines_untouched_and_idempotent() {
        let r = Registry::new();
        let line = "opened token list view for 3 items";
        assert_eq!(scrub(line, &r), line);
        let once = scrub("password=abcdefg", &r);
        assert_eq!(scrub(&once, &r), once);
    }

    #[test]
    fn value_split_across_writes_is_caught() {
        let r = Registry::new();
        r.register("lat_canary_SECRET_123");
        let mut out = Vec::new();
        {
            let mut w = RedactingWriter::new(&mut out, r);
            w.write_all(b"before lat_canary").unwrap();
            w.write_all(b"_SECRET_123 after\n").unwrap();
        }
        let s = String::from_utf8(out).unwrap();
        assert!(!s.contains("lat_canary"));
        assert!(s.contains(REDACTED));
    }

    #[test]
    fn short_values_ignored() {
        let r = Registry::new();
        r.register("abc");
        assert_eq!(scrub("abc def", &r), "abc def");
    }
}
