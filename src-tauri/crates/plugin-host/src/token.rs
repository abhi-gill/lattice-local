//! The per-activation token table (D-05). `plugin_activate` mints a cryptographically random token
//! here; brokers resolve `token -> Activation` and trust nothing else. A token is NEVER persisted
//! and NEVER logged: `PluginToken` has a manual redacting `Debug`, and the table derives no `Debug`.

use crate::grants::Grants;
use rand::rngs::OsRng;
use rand::RngCore;
use std::collections::HashMap;
use std::sync::Mutex;

/// A curated plugin id (e.g. `obsidian-git`). Stable identity used in grant decisions.
pub type PluginId = String;

/// What a live token resolves to: the plugin's id, its evaluated grants, and its on-disk base path.
/// Holds NO token value, so cloning it around cannot leak the secret.
#[derive(Debug, Clone)]
pub struct Activation {
    pub id: PluginId,
    pub grants: Grants,
    pub base_path: String,
}

/// A freshly minted token. The secret hex lives here; `Debug` is redacted so it can never reach a
/// log line (threat T-05-05-4). Move it to the webview with `into_string`; keep it out of structs
/// that derive `Debug`.
pub struct PluginToken(String);

impl PluginToken {
    /// Borrow the raw hex (e.g. to register it with the redaction registry). Do not log it.
    pub fn as_str(&self) -> &str {
        &self.0
    }
    /// Consume the token, yielding the raw hex to hand to the activation result.
    pub fn into_string(self) -> String {
        self.0
    }
}

impl std::fmt::Debug for PluginToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never render the secret value, even in a panic / tracing span.
        f.write_str("PluginToken([REDACTED])")
    }
}

/// Maps live tokens to their activation. No `Debug` derive: the keys ARE secrets.
#[derive(Default)]
pub struct TokenTable {
    inner: Mutex<HashMap<String, Activation>>,
}

impl TokenTable {
    pub fn new() -> Self {
        Self::default()
    }

    /// Mint a random 32-byte (64 hex char) token and bind it to `activation`. The RNG is the OS CSPRNG
    /// (`OsRng`) so a webview cannot predict or forge a token (threat T-05-05-1).
    pub fn mint(&self, activation: Activation) -> PluginToken {
        let mut raw = [0u8; 32];
        OsRng.fill_bytes(&mut raw);
        let token: String = raw.iter().map(|b| format!("{b:02x}")).collect();
        self.inner.lock().unwrap_or_else(|p| p.into_inner()).insert(token.clone(), activation);
        PluginToken(token)
    }

    /// Resolve a token to its activation (cloned). Unknown / revoked token => `None` => deny upstream.
    pub fn by_token(&self, token: &str) -> Option<Activation> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner()).get(token).cloned()
    }

    /// Revoke a single token. Returns whether it existed.
    pub fn revoke(&self, token: &str) -> bool {
        self.inner.lock().unwrap_or_else(|p| p.into_inner()).remove(token).is_some()
    }

    /// Revoke every token bound to `id` (deactivate / kill). Returns whether any existed.
    pub fn revoke_id(&self, id: &str) -> bool {
        let mut m = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let before = m.len();
        m.retain(|_, a| a.id != id);
        m.len() != before
    }

    /// Whether a token currently resolves (test / introspection helper).
    pub fn is_active(&self, token: &str) -> bool {
        self.inner.lock().unwrap_or_else(|p| p.into_inner()).contains_key(token)
    }

    /// Whether any live token is bound to `id` (drives the `active` flag in `plugin_list`).
    pub fn has_id(&self, id: &str) -> bool {
        self.inner.lock().unwrap_or_else(|p| p.into_inner()).values().any(|a| a.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn activation() -> Activation {
        Activation { id: "demo".into(), grants: Grants::default(), base_path: "/tmp/demo".into() }
    }

    #[test]
    fn mint_is_64_hex_and_resolves() {
        let table = TokenTable::new();
        let tok = table.mint(activation());
        let s = tok.into_string();
        assert_eq!(s.len(), 64, "token must be 32 bytes = 64 hex chars");
        assert!(s.bytes().all(|b| b.is_ascii_hexdigit()));
        assert!(table.by_token(&s).is_some());
    }

    #[test]
    fn mint_is_unique_per_activation() {
        let table = TokenTable::new();
        let a = table.mint(activation()).into_string();
        let b = table.mint(activation()).into_string();
        assert_ne!(a, b, "each activation mints a distinct token (D-05)");
    }

    #[test]
    fn revoke_makes_token_unknown() {
        let table = TokenTable::new();
        let s = table.mint(activation()).into_string();
        assert!(table.revoke(&s));
        assert!(table.by_token(&s).is_none(), "revoked token must not resolve");
        assert!(!table.revoke(&s), "second revoke is a no-op");
    }

    #[test]
    fn debug_never_prints_the_token_value() {
        let table = TokenTable::new();
        let tok = table.mint(activation());
        let dbg = format!("{tok:?}");
        assert!(dbg.contains("REDACTED"));
        assert!(!dbg.contains(tok.as_str()), "Debug must not leak the secret token (T-05-05-4)");
    }
}
