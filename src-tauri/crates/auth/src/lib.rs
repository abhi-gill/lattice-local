//! auth — OIDC discovery + OAuth2 PKCE (S256) loopback flow re-skinned onto openidconnect/oauth2,
//! reusing the brain-client oauth hardening (state + RFC 9207 iss checks, keychain store) for the
//! built-in account and editable OAuth presets (D-09/D-10, AUTH-01..04).
//!
//! 03-02 defined the record/error contracts (secret-free config, keychain-only tokens). 03-12 fills
//! the bodies: the built-in account client (`account`), the keychain-only token store (`store`), the
//! loopback redirect listener (`loopback`), and the OIDC discovery + OAuth2 PKCE flow (`oidc`).

pub mod account;
pub mod error;
pub mod loopback;
pub mod oidc;
pub mod store;
pub mod types;

pub use account::{account_create, account_login, logout};
pub use error::AuthError;
pub use oidc::{token_secret_key, OidcFlow, AUTH_SECRET_KIND};
pub use store::TokenStore;
pub use types::{
    default_presets, AccountCredentials, AuthKind, AuthPresetSummary, AuthProviderSummary, AuthStatus,
    IssuerConfig, OidcPreset, TokenBundle,
};
