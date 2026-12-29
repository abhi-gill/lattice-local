//! Keychain-only token store (AUTH-04, D-13) — the SOLE place a token bundle is written and read.
//!
//! A successful account or OIDC/OAuth2 sign-in produces a [`TokenBundle`]; this module serializes it
//! to a compact JSON object and stores it in the OS keychain THROUGH the `secrets::chunked` layer
//! (03-06), so a bundle larger than the Windows Credential Manager 2560-byte cap survives by splitting
//! across numbered sibling entries (03-RESEARCH Pitfall 1). The wrapping-key alternative (ciphertext in
//! a file) was rejected (D-13): there is NO file I/O in this module — a token NEVER touches a file or a
//! log. Every secret-bearing string is registered with the [`redact::Registry`] on BOTH save and load
//! BEFORE the value can reach the store, so even a failing write cannot leak it (T-03-12-2).
//!
//! Sole-reader discipline (03-18 audit S2): [`TokenStore::load`] and `oidc.rs`'s token exchange are the
//! only readers of a `sync-auth:<id>` entry. The bundle is non-`Serialize` by type ([`TokenBundle`]),
//! so it can never be a Tauri command return value — the keychain is the only place a token can land.
//!
//! Negative control (03-05 D-17): the off-by-default `neg_token_to_disk` feature is forwarded to
//! `secrets` (see Cargo.toml); when enabled, the `chunked::set` below ALSO leaks the token to disk via
//! `secrets::neg`, so 03-18's keychain-only audit FAILS — proving the audit bites. No fs code lives here.

use std::sync::Arc;

use redact::Registry;
use secrets::{chunked, ExposeSecret, SecretKey, SecretStore, SecretString};
use serde_json::Value;

use crate::error::AuthError;
use crate::oidc::token_secret_key;
use crate::types::TokenBundle;

/// JSON field names for the serialized bundle. Kept tiny so the stored blob stays compact.
const F_ACCESS: &str = "access";
const F_REFRESH: &str = "refresh";

/// A keychain-backed token store bound to ONE `sync-auth:<key_id>` entry. Holds the shared
/// [`SecretStore`], the derived [`SecretKey`], and the log-redaction [`Registry`].
pub struct TokenStore {
    store: Arc<dyn SecretStore>,
    key: SecretKey,
    registry: Registry,
}

impl TokenStore {
    /// Build a store for `key_id` (the stable account/provider key). The entry lives under
    /// `sync-auth:<key_id>` (D-13).
    pub fn new(store: Arc<dyn SecretStore>, registry: Registry, key_id: &str) -> Result<Self, AuthError> {
        Ok(Self { store, key: token_secret_key(key_id)?, registry })
    }

    /// Register each secret-bearing string with the redactor so it is scrubbed from any log line.
    fn register(&self, bundle_json: &Value) {
        for field in [F_ACCESS, F_REFRESH] {
            if let Some(s) = bundle_json.get(field).and_then(Value::as_str) {
                self.registry.register(s);
            }
        }
    }

    /// Write `bundle` to the keychain through the chunking layer (AUTH-04). The access and refresh
    /// tokens are registered for redaction BEFORE the value touches the store.
    pub fn save(&self, bundle: &TokenBundle) -> Result<(), AuthError> {
        let mut obj = serde_json::Map::new();
        obj.insert(F_ACCESS.into(), Value::String(bundle.access().expose_secret().to_string()));
        if let Some(refresh) = bundle.refresh() {
            obj.insert(F_REFRESH.into(), Value::String(refresh.expose_secret().to_string()));
        }
        let v = Value::Object(obj);
        self.register(&v);
        let serialized = serde_json::to_string(&v).map_err(|_| AuthError::Keychain)?;
        chunked::set(self.store.as_ref(), &self.key, SecretString::from(serialized)).map_err(map_store_err)
    }

    /// Read and reassemble the bundle (the ONLY token read path besides the OIDC exchange). Returns
    /// `None` when no entry exists. Re-registers the tokens for redaction on every load.
    pub fn load(&self) -> Result<Option<TokenBundle>, AuthError> {
        let Some(raw) = chunked::get(self.store.as_ref(), &self.key).map_err(map_store_err)? else {
            return Ok(None);
        };
        let v: Value = serde_json::from_str(raw.expose_secret()).map_err(|_| AuthError::Keychain)?;
        self.register(&v);
        let access = v.get(F_ACCESS).and_then(Value::as_str).ok_or(AuthError::Keychain)?;
        let refresh = v.get(F_REFRESH).and_then(Value::as_str);
        Ok(Some(TokenBundle::new(
            SecretString::from(access.to_string()),
            refresh.map(|r| SecretString::from(r.to_string())),
        )))
    }

    /// Remove the bundle and every numbered chunk (logout).
    pub fn clear(&self) -> Result<(), AuthError> {
        chunked::delete(self.store.as_ref(), &self.key).map_err(map_store_err)
    }
}

/// Map a `secrets` backend error to an auth error without leaking its message.
fn map_store_err(e: secrets::SecretError) -> AuthError {
    match e {
        // A key whose id collides with the `#` chunk scheme — treat as a keychain fault.
        secrets::SecretError::InvalidKey => AuthError::Keychain,
        secrets::SecretError::Backend(_) => AuthError::Keychain,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use secrets::MemoryStore;

    fn mem() -> Arc<dyn SecretStore> {
        Arc::new(MemoryStore::new())
    }

    #[test]
    fn roundtrips_access_and_refresh_through_keychain() {
        let store = mem();
        let reg = Registry::new();
        let ts = TokenStore::new(store.clone(), reg.clone(), "acme").unwrap();

        assert!(ts.load().unwrap().is_none(), "no bundle before save");

        let bundle = TokenBundle::new(
            SecretString::from("access-canary-abcdef".to_string()),
            Some(SecretString::from("refresh-canary-123456".to_string())),
        );
        ts.save(&bundle).unwrap();

        let back = ts.load().unwrap().expect("bundle present after save");
        assert_eq!(back.access().expose_secret(), "access-canary-abcdef");
        assert_eq!(back.refresh().unwrap().expose_secret(), "refresh-canary-123456");

        // Both tokens were registered for redaction on save/load.
        let scrubbed = redact::scrub("x access-canary-abcdef y refresh-canary-123456 z", &reg);
        assert!(!scrubbed.contains("canary"), "tokens must be redacted: {scrubbed}");
    }

    #[test]
    fn stores_only_access_when_no_refresh() {
        let store = mem();
        let ts = TokenStore::new(store, Registry::new(), "noref").unwrap();
        ts.save(&TokenBundle::new(SecretString::from("just-access-xyz".to_string()), None)).unwrap();
        let back = ts.load().unwrap().unwrap();
        assert_eq!(back.access().expose_secret(), "just-access-xyz");
        assert!(back.refresh().is_none());
    }

    #[test]
    fn clear_removes_the_bundle() {
        let store = mem();
        let ts = TokenStore::new(store, Registry::new(), "bye").unwrap();
        ts.save(&TokenBundle::new(SecretString::from("to-be-cleared-value".to_string()), None)).unwrap();
        ts.clear().unwrap();
        assert!(ts.load().unwrap().is_none(), "cleared bundle reads back as None");
    }

    /// AUTH-04: a bundle larger than the Windows 2560-byte cap round-trips byte-identical through the
    /// chunking layer — stored only in the keychain (never a file).
    #[test]
    fn oversize_bundle_survives_the_windows_cap_via_chunking() {
        let store = mem();
        let ts = TokenStore::new(store, Registry::new(), "big").unwrap();
        let big = "T".repeat(4096); // > 2560-byte cap
        ts.save(&TokenBundle::new(SecretString::from(big.clone()), None)).unwrap();
        let back = ts.load().unwrap().unwrap();
        assert_eq!(back.access().expose_secret(), big, "chunked bundle must round-trip byte-identical");
    }
}
