//! Brain errors: sanitized, machine-coded, never interpolating caller-provided text (D-14).

use serde::{Serialize, Serializer};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BrainError {
    #[error("[brain/auth_required] authentication required")]
    AuthRequired,
    #[error("[brain/unknown] unknown brain")]
    UnknownBrain,
    #[error("[brain/scope] operation not permitted by brain scope")]
    Scope,
    #[error("[brain/endpoint_blocked] endpoint blocked: {0}")]
    EndpointBlocked(&'static str),
    #[error("[brain/offline] brain unreachable")]
    Offline,
    #[error("[brain/invalid] invalid request: {0}")]
    Invalid(&'static str),
    #[error("[brain/not_implemented] not implemented: {0}")]
    NotImplemented(&'static str),
    #[error("[brain/internal] internal error")]
    Internal,
}

impl BrainError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::AuthRequired => "auth_required",
            Self::UnknownBrain => "unknown",
            Self::Scope => "scope",
            Self::EndpointBlocked(_) => "endpoint_blocked",
            Self::Offline => "offline",
            Self::Invalid(_) => "invalid",
            Self::NotImplemented(_) => "not_implemented",
            Self::Internal => "internal",
        }
    }
}

impl Serialize for BrainError {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> Vec<BrainError> {
        vec![
            BrainError::AuthRequired,
            BrainError::UnknownBrain,
            BrainError::Scope,
            BrainError::EndpointBlocked("private address"),
            BrainError::Offline,
            BrainError::Invalid("bad"),
            BrainError::NotImplemented("later"),
            BrainError::Internal,
        ]
    }

    #[test]
    fn display_has_prefix_matching_code() {
        for e in all() {
            assert!(e.to_string().starts_with(&format!("[brain/{}]", e.code())), "{e}");
        }
    }

    #[test]
    fn codes_exact() {
        let codes: Vec<_> = all().iter().map(|e| e.code()).collect();
        assert_eq!(
            codes,
            ["auth_required", "unknown", "scope", "endpoint_blocked", "offline", "invalid", "not_implemented", "internal"]
        );
    }

    #[test]
    fn serializes_as_string() {
        let v = serde_json::to_value(BrainError::Offline).unwrap();
        assert_eq!(v, "[brain/offline] brain unreachable");
    }
}
