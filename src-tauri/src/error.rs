//! Typed, non-leaking command error. Serializes as a plain string.

#[derive(Debug, thiserror::Error)]
#[allow(dead_code)]
pub enum AppError {
    #[error("path escapes vault")]
    PathEscape,
    #[error("file changed on disk since it was read")]
    Conflict { current_hash: String },
    #[error("not valid UTF-8 text")]
    NotText,
    #[error("path is not accessible")]
    Denied,
    #[error("target already exists")]
    Exists,
    #[error("invalid argument: {0}")]
    Invalid(&'static str),
    #[error("no vault is open")]
    NoVault,
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    /// Never include the secret value in this message.
    #[error("keychain: {0}")]
    Keychain(String),
    #[error("update: {0}")]
    Update(String),
    /// Blocked-agent alert settings (LCC-04). The message is a validation reason; it never carries a secret.
    #[error("{0}")]
    Alerts(String),
    #[error("not implemented ({0})")]
    NotImplemented(&'static str),
    #[error("link scheme not allowed")]
    LinkScheme,
    #[error("{0}")]
    Brain(#[from] brain_client::BrainError),
    #[error("{0}")]
    Plugin(#[from] crate::commands::plugins::PluginError),
    /// Phase 3 sync surface (D-03). Serializes as the `[sync/<code>] ...` string.
    #[error("{0}")]
    Sync(#[from] sync_core::SyncError),
    /// Phase 3 E2E crypto surface (D-05). Serializes as the `[crypto/<code>] ...` string.
    #[error("{0}")]
    Crypto(#[from] sync_crypto::SyncCryptoError),
    /// Phase 3 auth surface (D-09/D-13). Serializes as the `[auth/<code>] ...` string.
    #[error("{0}")]
    Auth(#[from] auth::AuthError),
    /// LCC-30 dashboard: a fixed reason code and message, serialized as `[dashboard/<code>] <message>` (never server text or a secret).
    #[error("{0}")]
    Dashboard(#[from] cc_session::DashError),
}

impl From<vault_fs::VaultError> for AppError {
    fn from(e: vault_fs::VaultError) -> Self {
        match e {
            vault_fs::VaultError::PathEscape => AppError::PathEscape,
            vault_fs::VaultError::Conflict { current_hash } => AppError::Conflict { current_hash },
            vault_fs::VaultError::NotText => AppError::NotText,
            vault_fs::VaultError::Denied => AppError::Denied,
            vault_fs::VaultError::Exists => AppError::Exists,
            vault_fs::VaultError::Io(e) => AppError::Io(e),
        }
    }
}

impl serde::Serialize for AppError {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serializes_as_string() {
        let v = serde_json::to_value(AppError::PathEscape).unwrap();
        assert_eq!(v, serde_json::json!("path escapes vault"));
    }

    #[test]
    fn brain_error_serializes_with_code_prefix() {
        let v = serde_json::to_value(AppError::Brain(brain_client::BrainError::AuthRequired)).unwrap();
        assert!(v.as_str().unwrap().starts_with("[brain/auth_required]"));
    }

    #[test]
    fn dashboard_error_serializes_with_code_prefix() {
        let v = serde_json::to_value(AppError::Dashboard(cc_session::DashError::new("bad_password"))).unwrap();
        assert_eq!(v, serde_json::json!("[dashboard/bad_password] The control center refused the saved password. Set it again."));
    }

    #[test]
    fn sync_auth_crypto_errors_serialize_with_code_prefix() {
        let s = serde_json::to_value(AppError::Sync(sync_core::SyncError::NotImplemented("sync_now"))).unwrap();
        assert!(s.as_str().unwrap().starts_with("[sync/not_implemented]"), "{s}");
        let a = serde_json::to_value(AppError::Auth(auth::AuthError::NotImplemented("auth_status"))).unwrap();
        assert!(a.as_str().unwrap().starts_with("[auth/not_implemented]"), "{a}");
        let c = serde_json::to_value(AppError::Crypto(sync_crypto::SyncCryptoError::KeysRequired)).unwrap();
        assert!(c.as_str().unwrap().starts_with("[crypto/keys_required]"), "{c}");
    }
}
