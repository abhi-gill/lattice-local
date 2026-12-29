//! `open_external`: hand an http/https/mailto/obsidian link to the system. Everything else is refused (T-01-48).
//! `obsidian://` is allowed so the companion can open notes in Obsidian (the editor) instead of in-app.

use crate::error::AppError;
use std::sync::Arc;
use tauri::State;

const MAX_URL_LEN: usize = 2048;
const ALLOWED_PREFIXES: [&str; 4] = ["http://", "https://", "mailto:", "obsidian://"];

/// Launches a validated URL. Production uses the OS; tests record.
pub trait Opener {
    fn open(&self, url: &str) -> Result<(), AppError>;
}

pub struct SystemOpener;

impl Opener for SystemOpener {
    fn open(&self, url: &str) -> Result<(), AppError> {
        open::that_detached(url).map_err(AppError::Io)
    }
}

/// Managed opener (swappable in tests).
pub struct OpenerState(pub Arc<dyn Opener + Send + Sync>);

impl Default for OpenerState {
    fn default() -> Self {
        Self(Arc::new(SystemOpener))
    }
}

/// Manual allowlist (no url crate): case-insensitive scheme prefix, bounded length,
/// no whitespace or control characters anywhere (leading/trailing whitespace is rejected, not trimmed).
pub fn validate_external_url(s: &str) -> Result<&str, AppError> {
    if s.is_empty() || s.len() > MAX_URL_LEN || s.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(AppError::LinkScheme);
    }
    let lower = s.to_ascii_lowercase();
    for p in ALLOWED_PREFIXES {
        if lower.starts_with(p) && lower.len() > p.len() {
            return Ok(s);
        }
    }
    Err(AppError::LinkScheme)
}

#[tauri::command]
pub fn open_external(url: String, opener: State<'_, OpenerState>) -> Result<(), AppError> {
    let u = validate_external_url(&url)?;
    opener.0.open(u)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Recorder(Mutex<Vec<String>>);
    impl Opener for Recorder {
        fn open(&self, url: &str) -> Result<(), AppError> {
            self.0.lock().unwrap().push(url.to_string());
            Ok(())
        }
    }

    fn run(rec: &Recorder, url: &str) -> Result<(), AppError> {
        rec.open(validate_external_url(url)?)
    }

    #[test]
    fn https_http_mailto_are_allowed_and_recorded() {
        let r = Recorder::default();
        for u in ["https://example.com/a?b=1", "http://example.com", "mailto:a@b.c"] {
            run(&r, u).unwrap();
        }
        assert_eq!(r.0.lock().unwrap().len(), 3);
        assert_eq!(r.0.lock().unwrap()[0], "https://example.com/a?b=1");
    }

    #[test]
    fn obsidian_deep_links_are_allowed_and_recorded() {
        let r = Recorder::default();
        let u = "obsidian://open?vault=My%20Vault&file=_System%2Fpm%2Fboard.md";
        run(&r, u).unwrap();
        assert_eq!(r.0.lock().unwrap().len(), 1);
        assert_eq!(r.0.lock().unwrap()[0], u);
        // Case-insensitive scheme match, and scheme-only is still refused.
        assert!(validate_external_url("Obsidian://open?vault=V").is_ok());
        assert!(validate_external_url("obsidian://").is_err());
    }

    #[test]
    fn scheme_match_is_case_insensitive() {
        assert!(validate_external_url("HTTPS://example.com").is_ok());
        assert!(validate_external_url("MailTo:a@b.c").is_ok());
    }

    #[test]
    fn file_scheme_is_refused() {
        assert!(validate_external_url("file:///etc/passwd").is_err());
    }

    #[test]
    fn javascript_and_data_are_refused() {
        assert!(validate_external_url("javascript:alert(1)").is_err());
        assert!(validate_external_url("data:text/html,<script>1</script>").is_err());
    }

    #[test]
    fn other_schemes_are_refused() {
        for u in ["ftp://x", "tel:1", "vscode://x", "ssh://h", "//example.com", "example.com"] {
            assert!(validate_external_url(u).is_err(), "{u}");
        }
    }

    #[test]
    fn empty_and_scheme_only_are_refused() {
        assert!(validate_external_url("").is_err());
        assert!(validate_external_url("https://").is_err());
    }

    #[test]
    fn over_length_is_refused() {
        let long = format!("https://example.com/{}", "a".repeat(2048));
        assert!(validate_external_url(&long).is_err());
        let ok = format!("https://e.co/{}", "a".repeat(2000));
        assert!(validate_external_url(&ok).is_ok());
    }

    #[test]
    fn control_chars_and_whitespace_are_refused() {
        for u in [
            "https://a.com/\u{0}x",
            "https://a.com/\nx",
            "https://a.com/a b",
            " https://a.com",
            "https://a.com ",
            "https://a.com/\u{7f}",
        ] {
            assert!(validate_external_url(u).is_err(), "{u:?}");
        }
    }

    #[test]
    fn error_message_is_stable() {
        assert_eq!(validate_external_url("file:///x").unwrap_err().to_string(), "link scheme not allowed");
    }

    #[test]
    fn refused_url_never_reaches_the_opener() {
        let r = Recorder::default();
        assert!(run(&r, "javascript:alert(1)").is_err());
        assert!(r.0.lock().unwrap().is_empty());
    }
}
