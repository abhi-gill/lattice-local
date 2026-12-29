//! VDK wrap hierarchy + age identities (03-07, D-05, 03-RESEARCH Pattern 5).
//!
//! A random Vault Data Key (VDK, [`crate::Vdk`]) is wrapped — age-encrypted (X25519 +
//! ChaCha20-Poly1305) — once per enrolled device public key AND once to the recovery public key.
//! Only the matching private identity unwraps it; the VDK is never stored bare. Device private
//! keys live in the OS keychain; the recovery private key IS the offline recovery kit (03-10).
//!
//! No AEAD is hand-rolled here: `age` owns recipients, nonces, framing, and the ChaCha20-Poly1305
//! payload (D-05).

use crate::error::SyncCryptoError;
use crate::types::{Vdk, WrappedVdk};
use secrets::{ExposeSecret, SecretString};

/// An `age` X25519 secret identity (`AGE-SECRET-KEY-1…`) — a device key or the recovery key. Wraps
/// a non-`Serialize` [`SecretString`] (zeroized on drop), so a device or recovery private key can
/// never become a Tauri command return type / reach the webview, mirroring the [`Vdk`] discipline.
pub struct AgeIdentity(SecretString);

impl AgeIdentity {
    /// Generate a fresh random age X25519 identity (03-07). The caller keeps the secret in the
    /// keychain (device) or the passphrase-wrapped recovery kit, and publishes only
    /// [`AgeIdentity::recipient`].
    pub fn generate() -> Self {
        // `age::x25519::Identity::generate()` draws from the OS CSPRNG (OsRng) internally.
        let identity = age::x25519::Identity::generate();
        // `to_string()` returns a `secrecy::SecretString` (same crate/version as `secrets`'), so
        // the bech32 secret string is held zeroized and never materialised as a bare `String`.
        Self(identity.to_string())
    }

    /// Reconstruct from a stored secret string (device keychain load / recovery unwrap path).
    pub fn from_secret(secret: SecretString) -> Self {
        Self(secret)
    }

    /// Rust-internal only: the secret identity string, for the `age` decryptor. Never a command
    /// return (it is a [`SecretString`], which has no `Serialize` impl).
    pub fn expose_secret(&self) -> &SecretString {
        &self.0
    }

    /// The matching public recipient (`age1…`) — safe to publish in a [`crate::DeviceIdentity`].
    pub fn recipient(&self) -> String {
        self.parsed().to_public().to_string()
    }

    /// Parse the stored secret string back into an `age` X25519 identity. A stored identity is
    /// always well-formed (we only ever store the output of [`age::x25519::Identity::to_string`]).
    fn parsed(&self) -> age::x25519::Identity {
        self.0
            .expose_secret()
            .parse::<age::x25519::Identity>()
            .expect("a stored AgeIdentity is a valid age x25519 identity")
    }
}

impl std::fmt::Debug for AgeIdentity {
    /// Never render the secret identity (mirrors `SecretString`'s redacted Debug).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AgeIdentity(..)")
    }
}

/// Wrap `vdk` to one recipient — a device pubkey or the recovery pubkey (03-07). Ciphertext only;
/// safe to store on the server (D-05). One call per enrolled device + one for recovery.
pub fn wrap_vdk(vdk: &Vdk, recipient: &str) -> WrappedVdk {
    let recipient: age::x25519::Recipient =
        recipient.parse().expect("wrap_vdk: recipient must be a valid age1… public key");
    let ciphertext =
        age::encrypt(&recipient, vdk.as_bytes()).expect("age encryption of a 32-byte VDK");
    WrappedVdk(ciphertext)
}

/// Unwrap `wrapped` with `identity` (03-07). Only the identity matching the recipient the VDK was
/// wrapped to succeeds; any other identity (or tampered ciphertext) returns
/// [`SyncCryptoError::Decrypt`].
pub fn unwrap_vdk(wrapped: &WrappedVdk, identity: &AgeIdentity) -> Result<Vdk, SyncCryptoError> {
    let id = identity.parsed();
    let mut bytes = age::decrypt(&id, &wrapped.0).map_err(|_| SyncCryptoError::Decrypt)?;
    let arr: [u8; 32] = bytes.as_slice().try_into().map_err(|_| SyncCryptoError::Decrypt)?;
    // The decrypted VDK now lives inside `Vdk` (zeroized on drop); scrub the transient buffer.
    use zeroize::Zeroize;
    bytes.zeroize();
    Ok(Vdk::from_bytes(arr))
}
