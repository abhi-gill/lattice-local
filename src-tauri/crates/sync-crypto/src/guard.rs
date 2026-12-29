//! The D-07 no-plaintext-fallback guard (03-10, SYNC-03, 03-RESEARCH Pattern 6, Pitfall 4).
//!
//! The vault record carries an **authenticated** `e2e` flag. A device that lacks the VDK (no
//! device key and no recovery kit) can learn E2E is on but cannot obtain keys, so it enters a hard
//! `E2E_LOCKED` state and MUST:
//! - refuse to write any decrypted-looking bytes,
//! - never treat ciphertext as plaintext, never disable E2E, never auto-create an unencrypted vault,
//! - block with `crypto/keys_required`, demanding device enrollment or the recovery kit.
//!
//! [`open_for_device`] is the enforcement point exercised by `tests/e2e.rs::no_plaintext_fallback`.
//! Behind the off-by-default `neg_crypto_plaintext_fallback` cargo feature, a mutation disables the
//! guard (returns the raw blob as if it were plaintext) so 03-18's run-negative-controls proves the
//! gate bites by FAILING that test. That feature is **never** in any `default` set.

use crate::envelope::decrypt_content;
use crate::error::SyncCryptoError;
use crate::types::{E2eState, Vdk};

/// Device-local E2E gate (03-RESEARCH Pattern 6). `Locked` is the hard stop when E2E is on but this
/// device holds neither a device key nor a recovery kit — the state in which no plaintext may ever
/// be produced (D-07).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum E2eGuard {
    /// This device holds the VDK (via its device key or a recovered identity) — decryption allowed.
    Unlocked,
    /// E2E is on and this device has no way to obtain the VDK — a hard refusal state.
    Locked,
}

impl E2eGuard {
    /// Decide the guard state for this device. `Locked` iff the vault's authenticated e2e flag is
    /// true and the device has neither a device key nor a recovery kit (D-07).
    pub fn for_device(vault_e2e_flag: bool, has_device_key: bool, has_recovery: bool) -> Self {
        if vault_e2e_flag && !has_device_key && !has_recovery {
            E2eGuard::Locked
        } else {
            E2eGuard::Unlocked
        }
    }

    /// `true` when this device is locked out of E2E data.
    pub fn is_locked(self) -> bool {
        matches!(self, E2eGuard::Locked)
    }

    /// Return `crypto/keys_required` when `Locked`; otherwise `Ok(())`. The actionable error that
    /// tells the caller to enroll the device or use the recovery kit — it never yields bytes.
    pub fn require_keys(self) -> Result<(), SyncCryptoError> {
        match self {
            E2eGuard::Locked => Err(SyncCryptoError::KeysRequired),
            E2eGuard::Unlocked => Ok(()),
        }
    }
}

/// Open a stored content blob for this device under the D-07 guard (03-10). Decrypts `blob_ct` ONLY
/// when this device actually holds the VDK. When the device has no VDK it REFUSES —
/// returning [`SyncCryptoError::KeysRequired`] (or [`SyncCryptoError::E2eLocked`]) — and NEVER
/// returns decrypted-looking bytes, never treats `blob_ct` as plaintext, never disables E2E.
///
/// `vdk: Some(_)` means this device holds the VDK (loaded from its device key or a recovered
/// identity); `None` means it does not. This is the exact behavior the `neg_crypto_plaintext_fallback`
/// negative control must FAIL (03-18).
pub fn open_for_device(
    e2e: E2eState,
    vdk: Option<&Vdk>,
    file_id: &str,
    blob_ct: &[u8],
) -> Result<Vec<u8>, SyncCryptoError> {
    // ── NEGATIVE CONTROL (declared off-by-default in 03-05; wired here for 03-18) ────────────────
    // When `neg_crypto_plaintext_fallback` is enabled, the D-07 guard is DISABLED: a keyless device
    // echoes the raw ciphertext back as if it were plaintext. This is a CATASTROPHIC downgrade and
    // exists ONLY to prove `no_plaintext_fallback` bites — it is NEVER in any `default` feature set.
    #[cfg(feature = "neg_crypto_plaintext_fallback")]
    {
        if vdk.is_none() {
            return Ok(blob_ct.to_vec());
        }
    }

    match vdk {
        // Device holds the VDK → decrypt normally (age owns the AEAD — D-05).
        Some(vdk) => decrypt_content(vdk, file_id, blob_ct),
        // No VDK → hard stop. Never return bytes, never echo ciphertext as plaintext (D-07).
        None => {
            // Prefer the explicit E2E_LOCKED code when the authenticated flag marks this device
            // locked; otherwise the actionable `crypto/keys_required`. A keyless device on a vault
            // that is NOT e2e still refuses here rather than echoing bytes.
            if e2e.locked {
                Err(SyncCryptoError::E2eLocked)
            } else {
                Err(SyncCryptoError::KeysRequired)
            }
        }
    }
}
