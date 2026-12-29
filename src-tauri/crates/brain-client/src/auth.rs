//! Credential resolution and bearer injection (plan 04-06, D-03, D-09).
//!
//! This module (and `oauth.rs` for the OAuth bundle) is the ONLY place in the crate that reads a
//! credential from the keychain. The key is derived from `cfg.id` here; no function accepts a
//! free-form (kind, id) for reads, so one brain's config can never fetch another brain's secret.
//! The value stays in Rust: `BrainAuth` is neither `Serialize` nor `Clone`, and its `Debug`
//! never prints the secret.

use crate::config::{AuthKind, BrainConfig};
use crate::error::BrainError;
use crate::id::BrainId;
use rmcp::transport::auth::AuthorizationManager;
use secrets::{ExposeSecret, SecretKey, SecretStore, SecretString};
use std::sync::Arc;

const MAX_CREDENTIAL_BYTES: usize = 8192;

pub enum BrainAuth {
    None,
    Bearer(SecretString),
    /// OAuth: the per-brain rmcp manager built by the oauth module from `brain-oauth:<id>` (the
    /// tokens stay inside it). `None` until `resolve_auth` attaches it.
    OAuth(Option<Box<AuthorizationManager>>),
}

impl BrainAuth {
    pub fn bearer(&self) -> Option<&SecretString> {
        match self {
            Self::Bearer(s) => Some(s),
            _ => None,
        }
    }
}

impl std::fmt::Debug for BrainAuth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::None => f.write_str("BrainAuth::None"),
            Self::Bearer(_) => f.write_str("BrainAuth::Bearer(<redacted>)"),
            Self::OAuth(_) => f.write_str("BrainAuth::OAuth(<redacted>)"),
        }
    }
}

fn bearer_key(id: &BrainId) -> Result<SecretKey, BrainError> {
    SecretKey::new("brain", id.as_str()).map_err(|_| BrainError::Internal)
}

fn oauth_key(id: &BrainId) -> Result<SecretKey, BrainError> {
    SecretKey::new("brain-oauth", id.as_str()).map_err(|_| BrainError::Internal)
}

/// Trim, strip an accidental leading `Bearer `, reject empty or control characters.
fn normalize(raw: &str) -> Result<String, BrainError> {
    let t = raw.trim();
    if t.eq_ignore_ascii_case("bearer") {
        return Err(BrainError::Invalid("empty credential"));
    }
    let t = match t.get(..7) {
        Some(p) if p.eq_ignore_ascii_case("bearer ") => t[7..].trim_start(),
        _ => t,
    };
    if t.is_empty() {
        return Err(BrainError::Invalid("empty credential"));
    }
    if t.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(BrainError::Invalid("invalid credential characters"));
    }
    Ok(t.to_string())
}

pub fn build_auth(
    cfg: &BrainConfig,
    store: &dyn SecretStore,
    reg: &redact::Registry,
) -> Result<BrainAuth, BrainError> {
    match cfg.auth {
        AuthKind::None => Ok(BrainAuth::None),
        AuthKind::OAuth => Ok(BrainAuth::OAuth(None)),
        AuthKind::Bearer => {
            let k = bearer_key(&cfg.id)?;
            let raw = store
                .get(&k)
                .map_err(|_| BrainError::Internal)?
                .ok_or(BrainError::AuthRequired)?;
            let value = normalize(raw.expose_secret())?;
            // NEGATIVE CONTROL (neg_log_secret): the bearer is logged and never registered for redaction.
            #[cfg(feature = "neg_log_secret")]
            tracing::warn!("brain auth resolved: {}", value);
            #[cfg(not(feature = "neg_log_secret"))]
            reg.register(&value);
            #[cfg(feature = "neg_log_secret")]
            let _ = reg;
            Ok(BrainAuth::Bearer(SecretString::from(value)))
        }
    }
}

/// Like `build_auth`, but also attaches the per-brain OAuth manager for an OAuth brain (async: the
/// stored bundle is loaded and the authorization server metadata re-discovered). A brain that never
/// signed in is `AuthRequired` without any network use.
pub async fn resolve_auth(
    cfg: &BrainConfig,
    store: &Arc<dyn SecretStore>,
    reg: &redact::Registry,
) -> Result<BrainAuth, BrainError> {
    match cfg.auth {
        AuthKind::OAuth => {
            let mgr = crate::oauth::attach(cfg, store.clone(), reg.clone()).await?;
            Ok(BrainAuth::OAuth(Some(Box::new(mgr))))
        }
        _ => build_auth(cfg, store.as_ref(), reg),
    }
}

/// Write-only credential entry (the only writer of `brain:<id>`). Trims, bounds the length and
/// rejects control characters; registers the value for log redaction BEFORE it is stored so even
/// a failing store call cannot leak it. Errors are static text and never echo the value.
pub fn store_credential(
    id: &BrainId,
    raw: &str,
    store: &dyn SecretStore,
    reg: &redact::Registry,
) -> Result<(), BrainError> {
    let v = raw.trim();
    if v.is_empty() || v.len() > MAX_CREDENTIAL_BYTES {
        return Err(BrainError::Invalid("credential length"));
    }
    if v.chars().any(|c| c.is_control()) {
        return Err(BrainError::Invalid("invalid credential characters"));
    }
    let k = bearer_key(id)?;
    #[cfg(not(feature = "neg_log_secret"))]
    {
        reg.register(v);
        // Also register the form build_auth hands to the wire (no accidental `Bearer ` prefix).
        if let Ok(n) = normalize(v) {
            reg.register(&n);
        }
    }
    #[cfg(feature = "neg_log_secret")]
    let _ = reg;
    store.set(&k, SecretString::from(v.to_string())).map_err(|_| BrainError::Internal)
}

/// Whether any credential (bearer or OAuth bundle) is stored for this brain. Never exposes values.
pub fn credential_exists(id: &BrainId, store: &dyn SecretStore) -> bool {
    [bearer_key(id), oauth_key(id)]
        .into_iter()
        .any(|k| k.ok().and_then(|k| store.exists(&k).ok()).unwrap_or(false))
}

/// Delete both the bearer credential and the OAuth bundle for a brain. Missing entries are fine.
pub fn purge_credentials(id: &BrainId, store: &dyn SecretStore) -> Result<(), BrainError> {
    for k in [bearer_key(id)?, oauth_key(id)?] {
        store.delete(&k).map_err(|_| BrainError::Internal)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Transport;
    use secrets::MemoryStore;
    use std::collections::BTreeMap;

    fn cfg(id: &str, auth: AuthKind) -> BrainConfig {
        BrainConfig {
            id: BrainId::parse(id).unwrap(),
            name: "t".into(),
            endpoint: "https://example.com/mcp".into(),
            transport: Transport::Http,
            auth,
            scopes: vec![],
            oauth_scopes: vec![],
            enabled: true,
            preset_id: None,
            slot_overrides: BTreeMap::new(),
            lifecycle: None,
            allow_private_network: false,
            credential_origin: None,
            stdio: None,
        }
    }

    fn put(store: &MemoryStore, kind: &str, id: &str, v: &str) {
        store.set(&SecretKey::new(kind, id).unwrap(), SecretString::from(v.to_string())).unwrap();
    }

    fn token(a: &BrainAuth) -> String {
        a.bearer().unwrap().expose_secret().to_string()
    }

    #[test]
    fn reads_own_key_only() {
        let s = MemoryStore::new();
        put(&s, "brain", "a", "token-for-brain-a");
        put(&s, "brain", "b", "token-for-brain-b");
        let reg = redact::Registry::new();
        let a = build_auth(&cfg("a", AuthKind::Bearer), &s, &reg).unwrap();
        assert_eq!(token(&a), "token-for-brain-a");
        let b = build_auth(&cfg("b", AuthKind::Bearer), &s, &reg).unwrap();
        assert_eq!(token(&b), "token-for-brain-b");
    }

    #[test]
    fn missing_credential_is_auth_required() {
        let s = MemoryStore::new();
        put(&s, "brain", "other", "token-for-other");
        let r = build_auth(&cfg("a", AuthKind::Bearer), &s, &redact::Registry::new());
        assert_eq!(r.unwrap_err(), BrainError::AuthRequired);
    }

    #[test]
    fn none_and_oauth_do_not_read() {
        let s = MemoryStore::new();
        let reg = redact::Registry::new();
        assert!(matches!(build_auth(&cfg("a", AuthKind::None), &s, &reg).unwrap(), BrainAuth::None));
        assert!(matches!(build_auth(&cfg("a", AuthKind::OAuth), &s, &reg).unwrap(), BrainAuth::OAuth(None)));
    }

    #[test]
    fn bearer_prefix_and_whitespace_stripped() {
        for raw in ["  tok-abcdef123\n", "Bearer tok-abcdef123", "bEaReR   tok-abcdef123 \r\n"] {
            let s = MemoryStore::new();
            put(&s, "brain", "a", raw);
            let a = build_auth(&cfg("a", AuthKind::Bearer), &s, &redact::Registry::new()).unwrap();
            assert_eq!(token(&a), "tok-abcdef123", "{raw:?}");
        }
    }

    #[test]
    fn control_chars_and_empty_rejected() {
        for raw in ["tok\u{0}en-abcdef", "tok-abc\ndef-ghi", "tok abc-def", "   ", "Bearer "] {
            let s = MemoryStore::new();
            put(&s, "brain", "a", raw);
            let r = build_auth(&cfg("a", AuthKind::Bearer), &s, &redact::Registry::new());
            assert!(matches!(r, Err(BrainError::Invalid(_))), "{raw:?}");
        }
    }

    #[test]
    fn redaction_registered_on_read() {
        let s = MemoryStore::new();
        put(&s, "brain", "a", "Bearer canary-secret-value");
        let reg = redact::Registry::new();
        build_auth(&cfg("a", AuthKind::Bearer), &s, &reg).unwrap();
        let out = redact::scrub("upstream echoed canary-secret-value here", &reg);
        assert!(!out.contains("canary-secret-value"), "{out}");
    }

    #[test]
    fn debug_does_not_print_value() {
        let a = BrainAuth::Bearer(SecretString::from("super-secret-xyz".to_string()));
        let d = format!("{a:?}");
        assert!(!d.contains("super-secret-xyz"));
        assert_eq!(d, "BrainAuth::Bearer(<redacted>)");
    }

    #[test]
    fn purge_deletes_both_kinds_and_only_that_brain() {
        let s = MemoryStore::new();
        put(&s, "brain", "a", "tok-a-aaaaaa");
        put(&s, "brain-oauth", "a", "{\"bundle\":1}");
        put(&s, "brain", "b", "tok-b-bbbbbb");
        let a = BrainId::parse("a").unwrap();
        assert!(credential_exists(&a, &s));
        purge_credentials(&a, &s).unwrap();
        assert!(!credential_exists(&a, &s));
        assert!(credential_exists(&BrainId::parse("b").unwrap(), &s));
        purge_credentials(&a, &s).unwrap(); // idempotent
    }

    #[test]
    fn credential_exists_counts_oauth_only() {
        let s = MemoryStore::new();
        put(&s, "brain-oauth", "a", "{\"bundle\":1}");
        assert!(credential_exists(&BrainId::parse("a").unwrap(), &s));
    }
}
