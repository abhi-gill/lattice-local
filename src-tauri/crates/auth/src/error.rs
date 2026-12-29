//! Auth errors: sanitized, machine-coded (`auth/<code>`), never interpolating IdP/caller text and
//! never carrying a token or password.

use serde::{Serialize, Serializer};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AuthError {
    /// Built-in account username/password rejected server-side.
    #[error("[auth/invalid_credentials] invalid credentials")]
    InvalidCredentials,
    /// OIDC discovery (`.well-known/openid-configuration`) failed.
    #[error("[auth/discovery_failed] OIDC discovery failed")]
    DiscoveryFailed,
    /// OAuth `state` (CSRF) mismatch on the loopback callback.
    #[error("[auth/state_mismatch] oauth state mismatch")]
    StateMismatch,
    /// Token bundle exceeds the keychain blob cap (Windows 2560-byte limit, D-13).
    #[error("[auth/token_too_large] token exceeds keychain capacity")]
    TokenTooLarge,
    /// OS keychain read/write failure.
    #[error("[auth/keychain] keychain error")]
    Keychain,
    /// Register-once stub placeholder (03-04, D-03): the command surface exists and is ACL-wired,
    /// but its body lands in a later plan. Carries the command name (a plain `&'static str`, never
    /// a secret) so the webview/tests can see which auth surface is still a stub.
    #[error("[auth/not_implemented] not implemented: {0}")]
    NotImplemented(&'static str),
}

impl AuthError {
    /// Stable machine code (`auth/invalid_credentials`, `auth/discovery_failed`, …).
    pub fn code(&self) -> &'static str {
        match self {
            Self::InvalidCredentials => "auth/invalid_credentials",
            Self::DiscoveryFailed => "auth/discovery_failed",
            Self::StateMismatch => "auth/state_mismatch",
            Self::TokenTooLarge => "auth/token_too_large",
            Self::Keychain => "auth/keychain",
            Self::NotImplemented(_) => "auth/not_implemented",
        }
    }
}

impl Serialize for AuthError {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> Vec<AuthError> {
        vec![
            AuthError::InvalidCredentials,
            AuthError::DiscoveryFailed,
            AuthError::StateMismatch,
            AuthError::TokenTooLarge,
            AuthError::Keychain,
            AuthError::NotImplemented("auth_stub"),
        ]
    }

    #[test]
    fn display_embeds_code() {
        for e in all() {
            assert!(e.to_string().starts_with(&format!("[{}]", e.code())), "{e}");
        }
    }

    #[test]
    fn codes_are_stable() {
        let codes: Vec<_> = all().iter().map(|e| e.code()).collect();
        assert_eq!(
            codes,
            ["auth/invalid_credentials", "auth/discovery_failed", "auth/state_mismatch", "auth/token_too_large", "auth/keychain", "auth/not_implemented"]
        );
    }
}
