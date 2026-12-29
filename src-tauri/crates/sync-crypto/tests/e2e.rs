//! SYNC-03 / SYNC-04 — E2E crypto round-trip, path + content ciphertext, no-plaintext-fallback, and
//! recovery, RED-first (plan 03-05, D-05/D-06/D-07/D-08, D-17).
//!
//! This is the spiciest gate in the phase: it specifies that the server can store ONLY ciphertext
//! for both content and paths, that a keyless device REFUSES rather than degrading to plaintext, and
//! that an offline recovery kit can rebuild the vault after a reinstall. The assertions are concrete
//! (realistic path/body canary substrings asserted ABSENT from ciphertext; keyless-device refusal
//! with a stable error code) even though they run RED now.
//!
//! RED: the envelope bodies are `unimplemented!()` until 03-07 (round-trip + ciphertext) and 03-10
//! (recovery kit + E2E_LOCKED guard). The suite compiles against the pinned surface and fails on
//! unimplemented BEHAVIOR, with messages naming those plans.

use std::collections::BTreeMap;

use secrets::SecretString;
use sync_crypto::{
    decrypt_content, decrypt_meta, encrypt_content, encrypt_meta, open_for_device,
    open_recovery_kit, seal_recovery_kit, unwrap_vdk, wrap_vdk, AgeIdentity, E2eState, PathMeta,
    SyncCryptoError, Vdk,
};

/// A realistic path a user would NOT want the server to learn (D-06). Asserted absent from `meta_ct`.
const CANARY_PATH: &str = "Secret Folder/Diary.md";
/// A realistic secret body substring. Asserted absent from `blob_ct` (D-05).
const CANARY_BODY: &str = "my therapist's name is Dr. Vesper and the safe code is 4417";

fn note_bytes() -> Vec<u8> {
    format!("---\nprivate: true\n---\n# Diary\n\n{CANARY_BODY}\n").into_bytes()
}

fn sample_meta() -> PathMeta {
    let mut vv = BTreeMap::new();
    vv.insert("device-a".to_string(), 3u64);
    PathMeta { path: CANARY_PATH.to_string(), vv, content_hash: blake3::hash(&note_bytes()).to_hex().to_string() }
}

/// True if `needle`'s bytes appear anywhere in `haystack`.
fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
}

/// SYNC-03 (03-07): content AND path-meta round-trip byte-identical through the VDK envelope.
#[test]
fn e2e_roundtrip() {
    let vdk = Vdk::generate();
    let file_id = "file-0001";
    let plaintext = note_bytes();

    let blob_ct = encrypt_content(&vdk, file_id, &plaintext);
    let got = decrypt_content(&vdk, file_id, &blob_ct).expect("03-07: content must decrypt");
    assert_eq!(got, plaintext, "03-07: content round-trip must be byte-identical");

    let meta = sample_meta();
    let meta_ct = encrypt_meta(&vdk, file_id, &meta);
    let got_meta = decrypt_meta(&vdk, file_id, &meta_ct).expect("03-07: meta must decrypt");
    assert_eq!(got_meta, meta, "03-07: PathMeta (path/vv/hash) round-trip must be exact");
}

/// SYNC-03 (03-07, D-06): the encrypted meta record leaks no plaintext path — the canary path
/// substring must be ABSENT from `meta_ct`.
#[test]
fn path_is_ciphertext() {
    let vdk = Vdk::generate();
    let meta_ct = encrypt_meta(&vdk, "file-0002", &sample_meta());
    assert!(
        !contains_bytes(&meta_ct, CANARY_PATH.as_bytes()),
        "03-07: meta_ct must not contain the plaintext path canary ({CANARY_PATH:?})",
    );
}

/// SYNC-03 (03-07, D-05): the encrypted content blob leaks no plaintext body — the canary body
/// substring must be ABSENT from `blob_ct`.
#[test]
fn content_is_ciphertext() {
    let vdk = Vdk::generate();
    let blob_ct = encrypt_content(&vdk, "file-0003", &note_bytes());
    assert!(
        !contains_bytes(&blob_ct, CANARY_BODY.as_bytes()),
        "03-07: blob_ct must not contain the plaintext body canary",
    );
}

/// SYNC-04 (03-07): the VDK wraps to a device pubkey AND a recovery pubkey; ONLY the matching
/// identity unwraps it. A device identity must not open the recovery wrap, and vice versa.
#[test]
fn vdk_wrap_per_device_and_recovery() {
    let vdk = Vdk::generate();
    let device = AgeIdentity::generate();
    let recovery = AgeIdentity::generate();

    let wrap_device = wrap_vdk(&vdk, &device.recipient());
    let wrap_recovery = wrap_vdk(&vdk, &recovery.recipient());

    // The device identity opens its own wrap and yields a working VDK.
    let vdk_from_device = unwrap_vdk(&wrap_device, &device).expect("03-07: device must unwrap its VDK");
    let file_id = "file-0004";
    let ct = encrypt_content(&vdk, file_id, b"hello");
    assert_eq!(
        decrypt_content(&vdk_from_device, file_id, &ct).expect("03-07"),
        b"hello",
        "03-07: the VDK unwrapped by the device key must decrypt content",
    );

    // The recovery identity opens the recovery wrap.
    unwrap_vdk(&wrap_recovery, &recovery).expect("03-07: recovery must unwrap its VDK");

    // Cross-use must fail: a device key cannot open the recovery wrap.
    assert!(
        matches!(unwrap_vdk(&wrap_recovery, &device), Err(SyncCryptoError::Decrypt)),
        "03-07: a non-matching identity must fail to unwrap (crypto/decrypt)",
    );
}

/// SYNC-04 (03-10): recovery kit round-trip. Enroll → wrap VDK to the recovery key → seal the kit →
/// simulate reinstall (drop everything) → open the kit with the passphrase → recover the recovery
/// identity → unwrap the VDK → decrypt the store.
#[test]
fn recovery_kit_roundtrip() {
    let vdk = Vdk::generate();
    let recovery = AgeIdentity::generate();
    let wrap_recovery = wrap_vdk(&vdk, &recovery.recipient());

    let file_id = "file-0005";
    let plaintext = note_bytes();
    let blob_ct = encrypt_content(&vdk, file_id, &plaintext);

    let passphrase = SecretString::from("correct horse battery staple".to_string());
    let kit = seal_recovery_kit(&recovery, &passphrase, "lattice-vault-1/v1");

    // --- simulate a reinstall: only the kit + passphrase survive ---
    let recovered_identity =
        open_recovery_kit(&kit, &passphrase).expect("03-10: kit must open with the right passphrase");
    let recovered_vdk =
        unwrap_vdk(&wrap_recovery, &recovered_identity).expect("03-10: recovered identity unwraps VDK");
    let got = decrypt_content(&recovered_vdk, file_id, &blob_ct).expect("03-10: decrypt after recovery");
    assert_eq!(got, plaintext, "03-10: recovery must restore byte-identical plaintext");
}

/// SYNC-04 (03-10): a wrong recovery passphrase fails cleanly with `crypto/bad_passphrase` — no
/// partial identity, no panic.
#[test]
fn recovery_wrong_passphrase_fails() {
    let recovery = AgeIdentity::generate();
    let kit = seal_recovery_kit(
        &recovery,
        &SecretString::from("the-real-passphrase-123".to_string()),
        "lattice-vault-1/v1",
    );
    let err = open_recovery_kit(&kit, &SecretString::from("wrong-passphrase".to_string()))
        .expect_err("03-10: a wrong passphrase must fail");
    assert!(matches!(err, SyncCryptoError::BadPassphrase), "03-10: must be crypto/bad_passphrase");
    assert_eq!(err.code(), "crypto/bad_passphrase");
}

/// SYNC-03 (03-10, Pattern 6, D-07): the critical negative control. A device with NO device key and
/// NO recovery kit, on an E2E-enabled vault, MUST refuse — returning `crypto/keys_required` (or
/// `crypto/e2e_locked`) and NEVER any decrypted-looking bytes. This is what the
/// `neg_crypto_plaintext_fallback` mutation must FAIL (03-18).
#[test]
fn no_plaintext_fallback() {
    let e2e = E2eState { enabled: true, locked: true };
    // Opaque ciphertext the keyless device can see but must not be able to turn into plaintext.
    let blob_ct = b"\x00\x01age-ciphertext-opaque-bytes\xff";

    let result = open_for_device(e2e, None, "file-0006", blob_ct);

    let err = result.expect_err("03-10: a keyless device must REFUSE, never return plaintext bytes");
    assert!(
        matches!(err, SyncCryptoError::KeysRequired | SyncCryptoError::E2eLocked),
        "03-10: refusal must be crypto/keys_required or crypto/e2e_locked, got {err:?}",
    );
    let code = err.code();
    assert!(
        code == "crypto/keys_required" || code == "crypto/e2e_locked",
        "03-10: stable refusal code, got {code}",
    );
}
