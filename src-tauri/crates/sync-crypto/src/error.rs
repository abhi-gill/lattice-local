//! Crypto errors: sanitized, machine-coded (`crypto/<code>`), never leaking key material or paths.

use serde::{Serialize, Serializer};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SyncCryptoError {
    /// This device has no VDK (no device key, no recovery) — enrollment or recovery required.
    #[error("[crypto/keys_required] vault keys required on this device")]
    KeysRequired,
    /// Hard stop: E2E is on but this device is locked out (D-07, no plaintext fallback).
    #[error("[crypto/e2e_locked] e2e locked: refusing plaintext fallback")]
    E2eLocked,
    /// AEAD open / unwrap failed (tampering, wrong key).
    #[error("[crypto/decrypt] decryption failed")]
    Decrypt,
    /// Recovery-kit passphrase did not unwrap the identity.
    #[error("[crypto/bad_passphrase] incorrect recovery passphrase")]
    BadPassphrase,
}

impl SyncCryptoError {
    /// Stable machine code (`crypto/keys_required`, `crypto/e2e_locked`, …).
    pub fn code(&self) -> &'static str {
        match self {
            Self::KeysRequired => "crypto/keys_required",
            Self::E2eLocked => "crypto/e2e_locked",
            Self::Decrypt => "crypto/decrypt",
            Self::BadPassphrase => "crypto/bad_passphrase",
        }
    }
}

impl Serialize for SyncCryptoError {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> Vec<SyncCryptoError> {
        vec![
            SyncCryptoError::KeysRequired,
            SyncCryptoError::E2eLocked,
            SyncCryptoError::Decrypt,
            SyncCryptoError::BadPassphrase,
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
            ["crypto/keys_required", "crypto/e2e_locked", "crypto/decrypt", "crypto/bad_passphrase"]
        );
    }
}
