use secrets::{ExposeSecret, KeyringStore, MemoryStore, SecretKey, SecretStore, SecretString, SERVICE};

fn s(v: &str) -> SecretString {
    SecretString::from(v.to_string())
}

#[test]
fn memory_round_trip() {
    let st = MemoryStore::new();
    let k = SecretKey::new("sync", "brain1").unwrap();
    assert!(!st.exists(&k).unwrap());
    st.set(&k, s("value-one-123")).unwrap();
    assert!(st.exists(&k).unwrap());
    assert_eq!(st.get(&k).unwrap().unwrap().expose_secret(), "value-one-123");
    st.set(&k, s("value-two-456")).unwrap();
    assert_eq!(st.get(&k).unwrap().unwrap().expose_secret(), "value-two-456");
    st.delete(&k).unwrap();
    assert!(!st.exists(&k).unwrap());
}

#[test]
fn key_naming_and_validation() {
    let k = SecretKey::new("brain", "abc").unwrap();
    assert_eq!(SERVICE, "app.lattice");
    assert_eq!(k.service(), "app.lattice");
    assert_eq!(k.account(), "brain:abc");
    for (a, b) in [("", "x"), ("x", ""), ("a:b", "x"), ("x", "a:b"), (" ", "x")] {
        assert!(SecretKey::new(a, b).is_err());
    }
}

#[test]
fn debug_does_not_leak() {
    let v = s("lat_debug_SECRET_789");
    assert!(!format!("{v:?}").contains("lat_debug_SECRET_789"));
}

/// Manual: real keychain round trip. Unsigned binaries re-prompt (Pitfall 10).
#[test]
#[ignore]
fn keyring_real_round_trip() {
    let st = KeyringStore::new();
    let k = SecretKey::new("test", "lattice-manual").unwrap();
    st.set(&k, s("manual-secret-123")).unwrap();
    assert!(st.exists(&k).unwrap());
    st.delete(&k).unwrap();
    assert!(!st.exists(&k).unwrap());
}
