//! Sync errors: sanitized, machine-coded, never interpolating remote/caller text. Codes are stable
//! strings (`sync/<code>`) so the webview and tests can branch on them without parsing prose.

use serde::{Serialize, Serializer};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SyncError {
    #[error("[sync/conflict] concurrent edit conflict")]
    Conflict,
    #[error("[sync/transport] sync transport error")]
    Transport,
    #[error("[sync/path_escape] remote path escapes the vault root")]
    PathEscape,
    /// A local persistence fault — the app-private SQLite manifest or an `atomic_write` of an
    /// applied blob failed. Sanitized: never carries the DB/io message (could embed a path).
    #[error("[sync/storage] local sync storage error")]
    Storage,
    #[error("[sync/e2e_locked] e2e locked: keys required on this device")]
    E2eLocked,
    #[error("[sync/auth_required] authentication required")]
    AuthRequired,
    /// Register-once stub placeholder (03-04, D-03): the command surface exists and is ACL-wired,
    /// but its body lands in a later plan. Carries the command name for the webview/tests to see
    /// which surface is still a stub. Not a secret — a plain `&'static str` command name.
    #[error("[sync/not_implemented] not implemented: {0}")]
    NotImplemented(&'static str),
}

impl SyncError {
    /// Stable machine code (`sync/conflict`, `sync/transport`, …).
    pub fn code(&self) -> &'static str {
        match self {
            Self::Conflict => "sync/conflict",
            Self::Transport => "sync/transport",
            Self::PathEscape => "sync/path_escape",
            Self::Storage => "sync/storage",
            Self::E2eLocked => "sync/e2e_locked",
            Self::AuthRequired => "sync/auth_required",
            Self::NotImplemented(_) => "sync/not_implemented",
        }
    }
}

impl Serialize for SyncError {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> Vec<SyncError> {
        vec![
            SyncError::Conflict,
            SyncError::Transport,
            SyncError::PathEscape,
            SyncError::Storage,
            SyncError::E2eLocked,
            SyncError::AuthRequired,
            SyncError::NotImplemented("sync_stub"),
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
            ["sync/conflict", "sync/transport", "sync/path_escape", "sync/storage", "sync/e2e_locked", "sync/auth_required", "sync/not_implemented"]
        );
    }
}
