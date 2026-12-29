//! Auth contracts: the built-in account (D-09), token bundle (keychain-only, D-13), sign-in status,
//! and the secret-free OAuth/OIDC preset + custom-issuer records (D-10, AUTH-01..04).
//!
//! Secret-free config invariant (D-10): the preset/issuer records below carry only an issuer URL, a
//! BYO (bring-your-own) public `client_id`, and scopes — never an OAuth client secret. Desktop apps
//! are public PKCE clients, so no secret is shipped or stored in config.

use secrets::SecretString;
use serde::{Deserialize, Serialize};

/// Which sign-in mechanism is in use. GitHub is OAuth2-only (no OIDC discovery / id_token), so it
/// is modelled as `OAuth2` rather than `Oidc` (03-RESEARCH Pitfall 7).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AuthKind {
    /// Built-in username/password account against the custom backend (D-09).
    Account,
    /// OIDC issuer via discovery (Google/Microsoft/custom).
    Oidc,
    /// Plain OAuth2 (GitHub) — userinfo via API, no id_token.
    OAuth2,
}

/// Credentials entered at the sign-in boundary for the built-in account (D-09). The password is a
/// non-`Serialize` [`SecretString`], so this type can never be serialized to the webview and is
/// never stored client-side — it exists only long enough to POST to the server for argon2id verify.
#[derive(Clone, Debug)]
pub struct AccountCredentials {
    username: String,
    password: SecretString,
}

impl AccountCredentials {
    pub fn new(username: impl Into<String>, password: SecretString) -> Self {
        Self { username: username.into(), password }
    }
    pub fn username(&self) -> &str {
        &self.username
    }
    /// Rust-internal only (token exchange). Never exposed as a command return.
    pub fn password(&self) -> &SecretString {
        &self.password
    }
}

/// Access (+ optional refresh) token pair. Both are non-`Serialize` [`SecretString`]s: the bundle
/// can never be a command return type and lives only in the OS keychain, never in files/logs
/// (D-13, AUTH-04).
#[derive(Clone, Debug)]
pub struct TokenBundle {
    access: SecretString,
    refresh: Option<SecretString>,
}

impl TokenBundle {
    pub fn new(access: SecretString, refresh: Option<SecretString>) -> Self {
        Self { access, refresh }
    }
    /// Rust-internal only. Never exposed as a command return.
    pub fn access(&self) -> &SecretString {
        &self.access
    }
    /// Rust-internal only. Never exposed as a command return.
    pub fn refresh(&self) -> Option<&SecretString> {
        self.refresh.as_ref()
    }
}

/// Serializable sign-in status for the webview — carries no secret, only booleans + a subject id.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthStatus {
    pub signed_in: bool,
    pub kind: AuthKind,
    /// The IdP/account subject (e.g. OIDC `sub`), if signed in.
    pub subject: Option<String>,
}

/// An editable OAuth/OIDC preset (D-10). Secret-free: issuer URL + a BYO public `client_id`
/// (empty by default, filled by the user) + scopes. Nothing is hardcoded-only.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OidcPreset {
    pub id: String,
    pub name: String,
    pub issuer_url: String,
    /// Public PKCE client id — editable, empty in the shipped defaults.
    pub client_id: String,
    pub scopes: Vec<String>,
}

/// A fully custom OIDC issuer added via settings (AUTH-03): discovery populates endpoints from
/// `issuer_url`. Same secret-free shape as a preset.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssuerConfig {
    pub issuer_url: String,
    pub client_id: String,
    pub scopes: Vec<String>,
}

/// Webview-facing summary of one editable OAuth/OIDC preset (D-10), returned by `auth_preset_list`.
/// Secret-free: issuer URL + BYO public `client_id` (public PKCE clients ship no secret) + scopes.
/// `has_client_id` lets the settings UI show "needs setup" without inspecting the value.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthPresetSummary {
    pub id: String,
    pub name: String,
    pub issuer_url: String,
    /// The public PKCE client id (editable, empty in shipped defaults). Public, not a secret (D-10).
    pub client_id: String,
    /// Convenience flag: whether `client_id` has been filled in.
    pub has_client_id: bool,
    pub scopes: Vec<String>,
    pub kind: AuthKind,
}

/// Webview-facing summary of a configured provider (preset or custom issuer), returned by
/// `auth_provider_set`. Secret-free — no client secret, no token, ever (D-10/D-13).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthProviderSummary {
    pub id: String,
    pub name: String,
    pub issuer_url: String,
    pub kind: AuthKind,
}

/// The shipped editable presets (D-10): Google/GitHub/Microsoft, each with an EMPTY `client_id`
/// the user fills in. No OAuth client secret is ever shipped (public PKCE clients).
pub fn default_presets() -> Vec<OidcPreset> {
    vec![
        OidcPreset {
            id: "google".into(),
            name: "Google".into(),
            issuer_url: "https://accounts.google.com".into(),
            client_id: String::new(),
            scopes: vec!["openid".into(), "email".into(), "profile".into()],
        },
        OidcPreset {
            // GitHub is OAuth2-only (no OIDC discovery); kept here as an editable preset record.
            id: "github".into(),
            name: "GitHub".into(),
            issuer_url: "https://github.com".into(),
            client_id: String::new(),
            scopes: vec!["read:user".into(), "user:email".into()],
        },
        OidcPreset {
            id: "microsoft".into(),
            name: "Microsoft".into(),
            issuer_url: "https://login.microsoftonline.com/common/v2.0".into(),
            client_id: String::new(),
            scopes: vec!["openid".into(), "email".into(), "profile".into()],
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_presets_are_secret_free_with_empty_client_id() {
        let presets = default_presets();
        assert_eq!(presets.len(), 3);
        for p in &presets {
            assert!(p.client_id.is_empty(), "preset {} ships a non-empty client_id", p.id);
            // Serialized preset must not leak any token-like secret.
            let json = serde_json::to_string(p).unwrap();
            assert!(!json.contains("secret"), "{json}");
        }
        let ids: Vec<&str> = presets.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, ["google", "github", "microsoft"]);
    }
}
