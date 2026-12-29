//! Built-in backend accounts: argon2id password hashing + opaque, server-revocable tokens.
//!
//! AUTH-01 / D-09: the built-in sign-in option is a backend username/password account. The password
//! is hashed SERVER-SIDE with argon2id (memory-hard, via the owner-approved `argon2` 0.6 crate) and
//! ONLY the PHC string is stored — never the password. Login verifies in constant time and issues an
//! opaque 256-bit random token (NOT a JWT: no `.`-delimited claims leak to the client). Tokens are
//! revocable server-side by deleting their row.

use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use argon2::Argon2;
use uuid::Uuid;

use crate::model::{Account, OpaqueToken};
use crate::store::{Store, StoreError};

#[derive(Debug, thiserror::Error)]
pub enum AccountError {
    #[error("username already taken")]
    DuplicateUser,
    #[error("password hashing failed")]
    Hash,
    #[error("store backend error")]
    Store,
}

impl From<StoreError> for AccountError {
    fn from(e: StoreError) -> Self {
        match e {
            StoreError::DuplicateUser => AccountError::DuplicateUser,
            StoreError::Backend => AccountError::Store,
        }
    }
}

/// argon2id PHC hash of a password (random salt, memory-hard default params). Hash only; the
/// password is never retained.
pub fn hash_password(password: &str) -> Result<String, AccountError> {
    Argon2::default()
        .hash_password(password.as_bytes())
        .map(|h| h.to_string())
        .map_err(|_| AccountError::Hash)
}

/// Constant-time argon2id verify of a password against a stored PHC string.
pub fn verify_password(password: &str, argon2_phc: &str) -> bool {
    <Argon2 as PasswordVerifier<str>>::verify_password(
        &Argon2::default(),
        password.as_bytes(),
        argon2_phc,
    )
    .is_ok()
}

/// A fresh opaque 256-bit token (two UUIDv4s, hex, no `.` — not a JWT).
pub fn new_opaque_token() -> OpaqueToken {
    OpaqueToken(format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple()))
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Create a built-in account: hash server-side, persist the PHC only (AUTH-01, D-09).
pub fn create_account(store: &Store, username: &str, password: &str) -> Result<Account, AccountError> {
    let argon2_phc = hash_password(password)?;
    let id = Uuid::new_v4().to_string();
    store.create_user(&id, username, &argon2_phc)?;
    Ok(Account { id, username: username.to_owned(), argon2_phc })
}

/// Verify a login; on success issue and persist an opaque, revocable token.
pub fn verify_login(store: &Store, username: &str, password: &str) -> Result<Option<OpaqueToken>, AccountError> {
    let Some((user_id, argon2_phc)) = store.user_by_username(username)? else {
        return Ok(None);
    };
    if !verify_password(password, &argon2_phc) {
        return Ok(None);
    }
    let token = new_opaque_token();
    store.insert_token(&token.0, &user_id, now_ms())?;
    Ok(Some(token))
}

/// Resolve a bearer token to its owning `user_id`, if valid.
pub fn verify_token(store: &Store, token: &str) -> Result<Option<String>, AccountError> {
    Ok(store.user_for_token(token)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;

    fn store() -> Store {
        Store::new(Connection::open_in_memory().unwrap()).unwrap()
    }

    #[test]
    fn right_password_verifies_wrong_rejected() {
        let phc = hash_password("s3cret-passphrase-xyz").unwrap();
        assert!(phc.starts_with("$argon2id$"), "must be an argon2id PHC string: {phc}");
        assert!(verify_password("s3cret-passphrase-xyz", &phc));
        assert!(!verify_password("wrong-password", &phc));
    }

    #[test]
    fn issued_token_is_opaque_not_jwt() {
        let OpaqueToken(t) = new_opaque_token();
        assert!(!t.is_empty());
        assert_ne!(t.split('.').count(), 3, "token must not be a 3-part JWT: {t}");
        assert!(!t.contains('.'), "opaque token carries no dotted claims: {t}");
    }

    #[test]
    fn create_then_login_issues_token_and_verifies() {
        let s = store();
        let acct = create_account(&s, "ada", "s3cret-passphrase-xyz").unwrap();
        assert!(acct.argon2_phc.starts_with("$argon2id$"));

        // Wrong password -> no token.
        assert!(verify_login(&s, "ada", "nope").unwrap().is_none());

        // Right password -> token that maps back to the account.
        let token = verify_login(&s, "ada", "s3cret-passphrase-xyz").unwrap().expect("token");
        assert_eq!(verify_token(&s, &token.0).unwrap().as_deref(), Some(acct.id.as_str()));
    }

    #[test]
    fn duplicate_username_is_rejected() {
        let s = store();
        create_account(&s, "ada", "pw-one-aaa").unwrap();
        assert!(matches!(
            create_account(&s, "ada", "pw-two-bbb"),
            Err(AccountError::DuplicateUser)
        ));
    }
}
