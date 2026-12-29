//! AUTH-04 — keychain chunking under the Windows Credential Manager cap, RED-first (plan 03-05,
//! D-13, 03-RESEARCH Pitfall 1, D-17).
//!
//! A token bundle can exceed Windows' 2560-byte per-entry cap. The `secrets::chunked` layer must
//! split it across numbered sibling entries and reassemble it byte-identical — keeping everything in
//! the keychain (never a file, D-13). The Windows cap is mac-testable with a `CappedStore` fixture
//! that rejects any single entry over 2560 bytes (03-RESEARCH: "mac-testable with MemoryStore
//! simulating a 2560-byte-per-entry cap").
//!
//! RED: `secrets::chunked::{set,get,delete}` are `unimplemented!()` until 03-06, so the chunking
//! tests fail naming that plan. The fixture itself IS implemented here (it is the oracle), so
//! `oversize_without_chunking_fails_on_capped_store` — the suite's own negative control proving the
//! cap actually bites — passes; the suite as a whole is RED.

use std::collections::HashMap;
use std::sync::Mutex;

use secrets::chunked::{self, MAX_CHUNK_BYTES};
use secrets::{ExposeSecret, Result, SecretError, SecretKey, SecretStore, SecretString};

/// A `SecretStore` that SIMULATES the Windows Credential Manager 2560-byte-per-entry blob cap: any
/// single `set` whose value exceeds the cap is rejected, exactly as Windows would fail. Records every
/// account name it currently holds so a test can prove all chunk parts were removed on delete.
struct CappedStore {
    cap: usize,
    map: Mutex<HashMap<String, String>>,
}

impl CappedStore {
    fn new(cap: usize) -> Self {
        Self { cap, map: Mutex::new(HashMap::new()) }
    }
    /// Account names currently present (for leftover-part assertions).
    fn present_accounts(&self) -> Vec<String> {
        self.map.lock().unwrap().keys().cloned().collect()
    }
}

impl SecretStore for CappedStore {
    fn set(&self, key: &SecretKey, value: SecretString) -> Result<()> {
        if value.expose_secret().len() > self.cap {
            return Err(SecretError::Backend(format!(
                "entry exceeds the {}-byte Windows credential cap",
                self.cap
            )));
        }
        self.map.lock().unwrap().insert(key.account(), value.expose_secret().to_string());
        Ok(())
    }
    fn get(&self, key: &SecretKey) -> Result<Option<SecretString>> {
        Ok(self.map.lock().unwrap().get(&key.account()).map(|s| SecretString::from(s.clone())))
    }
    fn delete(&self, key: &SecretKey) -> Result<()> {
        self.map.lock().unwrap().remove(&key.account());
        Ok(())
    }
}

/// A ~4 KB secret — comfortably over the 2560-byte cap, so chunking is required.
fn big_secret() -> SecretString {
    SecretString::from("T".repeat(4096))
}

fn token_key() -> SecretKey {
    SecretKey::new("sync-auth", "example.com").unwrap()
}

/// AUTH-04 (03-06): a ~4 KB secret stored through the chunking layer into a 2560-byte-capped store
/// round-trips byte-identical.
#[test]
fn chunked_4kb_roundtrip() {
    let store = CappedStore::new(MAX_CHUNK_BYTES);
    let key = token_key();
    let secret = big_secret();
    let original = secret.expose_secret().to_string();

    chunked::set(&store, &key, secret).expect("03-06: chunked set must succeed under the cap");
    let back = chunked::get(&store, &key).expect("03-06: chunked get").expect("03-06: value present");
    assert_eq!(back.expose_secret(), original, "03-06: chunked secret must round-trip byte-identical");
}

/// AUTH-04 (03-06): a small (<2560-byte) secret still round-trips (back-compat with Phase-4 tokens).
#[test]
fn single_small_secret_unchunked() {
    let store = CappedStore::new(MAX_CHUNK_BYTES);
    let key = SecretKey::new("brain-oauth", "gbrain").unwrap();
    let secret = SecretString::from("small-token-value-123".to_string());

    chunked::set(&store, &key, secret).expect("03-06: small set");
    let back = chunked::get(&store, &key).expect("03-06: small get").expect("03-06: present");
    assert_eq!(back.expose_secret(), "small-token-value-123", "03-06: small secret round-trips");
}

/// AUTH-04 (03-06): deleting a chunked secret removes EVERY numbered part — no orphan `<account>#n`
/// entry survives.
#[test]
fn chunk_delete_removes_all_parts() {
    let store = CappedStore::new(MAX_CHUNK_BYTES);
    let key = token_key();

    chunked::set(&store, &key, big_secret()).expect("03-06: set before delete");
    chunked::delete(&store, &key).expect("03-06: delete all parts");

    assert!(
        chunked::get(&store, &key).expect("03-06: get after delete").is_none(),
        "03-06: a deleted chunked secret must read back as None",
    );
    let leftovers: Vec<String> = store
        .present_accounts()
        .into_iter()
        .filter(|a| a == &key.account() || a.starts_with(&format!("{}#", key.account())))
        .collect();
    assert!(leftovers.is_empty(), "03-06: no chunk parts may survive delete, found {leftovers:?}");
}

/// The suite's own negative control (PASSES now): proves the capped store actually rejects an
/// un-chunked ~4 KB write, so the chunking tests above are meaningful. If this ever stopped failing,
/// the cap would be fake and `chunked_4kb_roundtrip` would prove nothing.
#[test]
fn oversize_without_chunking_fails_on_capped_store() {
    let store = CappedStore::new(MAX_CHUNK_BYTES);
    let key = token_key();
    let err = store.set(&key, big_secret()).expect_err("a >2560-byte single entry must be rejected");
    assert!(matches!(err, SecretError::Backend(_)), "the cap must reject oversize writes");
}

/// AUTH-04 / D-13 keychain-only invariant + its mapped negative control (03-18). Storing a token
/// through `chunked::set` must write to the keychain store ONLY — never to a file. The off-by-default
/// `neg_token_to_disk` feature deliberately leaks the token to a fixed temp path (`secrets::neg`), so
/// `run-negative-controls.sh` builds `--features neg_token_to_disk` and this test MUST FAIL — proving
/// the keychain-only guarantee actually bites. With the feature off (the shipped build) no file is
/// ever created and the test passes.
#[test]
fn token_never_touches_disk() {
    let leak = std::env::temp_dir().join("lattice-neg-token-to-disk.txt");
    // Clear any stale leak from a prior negative-control run so this assertion is deterministic.
    let _ = std::fs::remove_file(&leak);

    let store = CappedStore::new(MAX_CHUNK_BYTES);
    chunked::set(&store, &token_key(), big_secret()).expect("03-06: chunked set");

    assert!(
        !leak.exists(),
        "token leaked to disk at {} — keychain-only invariant violated (AUTH-04, D-13)",
        leak.display(),
    );
}
