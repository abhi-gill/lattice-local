//! sync-crypto — age envelope, Vault-Data-Key wrap hierarchy, encrypted path-meta, recovery kit,
//! and the no-plaintext guard for Lattice E2E sync (D-05/D-06/D-07/D-08).
//!
//! Contracts land in 03-02; crypto bodies land here: the `age` content envelope + VDK wrap
//! hierarchy + HKDF-keyed path-meta (03-07). The recovery kit + E2E_LOCKED guard land in 03-10.

pub mod envelope;
pub mod error;
pub mod guard;
pub mod pathmeta;
pub mod recovery;
pub mod types;
pub mod vdk;

// Content envelope (03-07).
pub use envelope::{decrypt_content, encrypt_content};
// No-plaintext-fallback E2E_LOCKED guard (03-10, D-07).
pub use guard::{open_for_device, E2eGuard};
// Passphrase-wrapped recovery kit (03-10, D-08).
pub use recovery::{open_recovery_kit, seal_recovery_kit};
// VDK wrap hierarchy + age identities (03-07).
pub use vdk::{unwrap_vdk, wrap_vdk, AgeIdentity};
// HKDF-subkeyed path-metadata records (03-07).
pub use pathmeta::{decrypt_meta, encrypt_meta};
pub use error::SyncCryptoError;
pub use types::{DeviceIdentity, E2eState, PathMeta, RecoveryKit, Vdk, WrappedVdk};
