//! Sync transport providers + the config-driven factory (D-15). The custom axum backend is the
//! default; the git provider is the alternative (03-14). Nothing is hardcoded-endpoint-only: a
//! provider is selected by its secret-free [`SyncProviderConfig`] and dialed at a configured
//! endpoint, and its credential is injected from the keychain (D-13), never baked into config.

pub mod custom;
pub mod git;

pub use custom::{CustomBackendProvider, TokenProvider};
pub use git::{GitCredentials, GitProvider};

use brain_client::netpolicy::build_http_client;
use serde::{Deserialize, Serialize};

use crate::error::SyncError;
use crate::provider::SyncProvider;
use crate::surface::{SyncProviderConfig, SyncProviderKind};

/// Select and build a provider from its secret-free config + an injected token source (D-15).
///
/// `custom` (the default) dials the configured sync-server endpoint over the hardened client;
/// `git` is the alternative and lands in 03-14. The token is injected (keychain read is the Tauri
/// layer's job, 03-16) so config stays secret-free.
pub fn build(
    config: &SyncProviderConfig,
    token: TokenProvider,
    allow_private: bool,
) -> Result<Box<dyn SyncProvider>, SyncError> {
    match config.kind {
        SyncProviderKind::Custom => {
            let endpoint = config.endpoint.as_deref().ok_or(SyncError::Transport)?;
            Ok(Box::new(CustomBackendProvider::new(endpoint, token, allow_private)?))
        }
        SyncProviderKind::Git => {
            // The git remote URL comes from the secret-free config; the credential (if any) is the
            // injected secret (keychain-resolved in the Tauri layer, 03-16, D-13) — an empty secret
            // means a public / local remote (e.g. the two-machine harness). The clone working
            // directory defaults to a deterministic per-remote cache path; 03-16 overrides it with
            // the app data dir. NOTE: git syncs PLAINTEXT paths/content by design (D-11).
            let remote_url = config.endpoint.as_deref().ok_or(SyncError::Transport)?;
            let secret = token();
            let creds = if secret.is_empty() {
                git::GitCredentials::None
            } else {
                git::GitCredentials::UserPass { username: "lattice".into(), secret }
            };
            let workdir = git::default_clone_dir(remote_url);
            Ok(Box::new(GitProvider::new(remote_url, workdir, "main", creds)?))
        }
    }
}

// ---- account bootstrap (test/harness helper) -------------------------------------------------

#[derive(Serialize)]
struct Credentials<'a> {
    username: &'a str,
    password: &'a str,
}

#[derive(Deserialize)]
struct SessionToken {
    token: String,
}

/// Register a built-in account (idempotent: a duplicate username is tolerated) and open a session,
/// returning its opaque Bearer token. Uses the same hardened client the provider does. The real
/// app performs this at the auth boundary and stores the token in the keychain (03-16, D-13); this
/// helper serves the two-machine harness and the provider round-trip test.
pub async fn create_account_and_token(
    endpoint: &str,
    username: &str,
    password: &str,
    allow_private: bool,
) -> Result<String, SyncError> {
    let base = endpoint.trim_end_matches('/').to_string();
    let client = build_http_client(allow_private).map_err(|_| SyncError::Transport)?;
    let creds = Credentials { username, password };

    // Create the account. 201 = created, 409 = already exists (both fine for an idempotent setup).
    let resp = client
        .post(format!("{base}/v1/accounts"))
        .json(&creds)
        .send()
        .await
        .map_err(|_| SyncError::Transport)?;
    let status = resp.status();
    if !status.is_success() && status.as_u16() != 409 {
        return Err(SyncError::Transport);
    }

    // Open a session and take the opaque token.
    let resp = client
        .post(format!("{base}/v1/sessions"))
        .json(&creds)
        .send()
        .await
        .map_err(|_| SyncError::Transport)?;
    if !resp.status().is_success() {
        return Err(SyncError::AuthRequired);
    }
    let body: SessionToken = resp.json().await.map_err(|_| SyncError::Transport)?;
    Ok(body.token)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::SyncCursor;
    use crate::types::FileId;
    use crate::vv::VersionVector;
    use std::sync::Arc;

    /// Spin the real 03-09 router on an ephemeral localhost port; returns `(base_url, store_dir)`.
    /// `store_dir` is kept alive by the caller so the SQLite file outlives the test body.
    async fn spawn_server() -> (String, tempfile::TempDir) {
        let store_dir = tempfile::tempdir().expect("store dir");
        let store = Arc::new(sync_server::open_store(store_dir.path()).expect("open store"));
        let app = sync_server::router::build(store);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (format!("http://{addr}"), store_dir)
    }

    fn token_provider(tok: String) -> TokenProvider {
        Arc::new(move || tok.clone())
    }

    #[tokio::test]
    async fn custom_provider_round_trips_a_blob_against_the_server() {
        let (base, _dir) = spawn_server().await;
        let token = create_account_and_token(&base, "ada", "s3cret-passphrase-xyz", true)
            .await
            .expect("account + session");
        let provider =
            CustomBackendProvider::new(&base, token_provider(token), true).expect("provider");

        let id = FileId::generate();
        let mut vv = VersionVector::new();
        vv.set(&crate::types::DeviceId::new("device-a"), 1);
        let body = b"---\ntitle: Welcome\n---\n# Welcome\n";

        // Push carries the client path as opaque meta + the note bytes as the blob.
        provider.push_note(&id, &vv, "Welcome.md", body).await.expect("push");

        // The change feed advertises the opaque id + the round-tripped version vector.
        let changes = provider.changes_since(&SyncCursor::default()).await.expect("changes");
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].file_id, id);
        assert_eq!(changes[0].vv, vv, "vv_summary round-trips the version vector");
        assert!(!changes[0].deleted);

        // The blob comes back byte-exact, and the path is recoverable from meta (D-06).
        assert_eq!(provider.fetch_blob(&id).await.expect("fetch"), body);
        assert_eq!(provider.fetch_path(&id).await.expect("path"), "Welcome.md");

        // Delete tombstones it: the blob body is gone (404 -> Transport on fetch).
        provider.delete(&id, &vv).await.expect("delete");
        assert!(provider.fetch_blob(&id).await.is_err(), "deleted blob no longer fetchable");
    }

    #[tokio::test]
    async fn an_unauthenticated_request_is_refused() {
        let (base, _dir) = spawn_server().await;
        // A bogus token must not pass the server's per-user auth extractor.
        let provider =
            CustomBackendProvider::new(&base, token_provider("not-a-real-token".into()), true)
                .expect("provider");
        assert!(
            provider.changes_since(&SyncCursor::default()).await.is_err(),
            "an invalid bearer token must be refused (per-user isolation)",
        );
    }

    #[test]
    fn factory_builds_the_custom_provider_from_config() {
        let config = SyncProviderConfig {
            id: None,
            name: "built-in".into(),
            kind: SyncProviderKind::Custom,
            endpoint: Some("http://127.0.0.1:8787".into()),
            make_default: true,
        };
        let provider = build(&config, token_provider("tok".into()), true);
        assert!(provider.is_ok(), "custom provider builds from a secret-free config (D-15)");
    }

    #[test]
    fn factory_builds_the_git_provider_from_config() {
        // A bare remote the git provider will clone lazily (no fetch happens at build time).
        let bare = tempfile::tempdir().expect("bare dir");
        git2::Repository::init_bare(bare.path()).expect("init bare");
        let config = SyncProviderConfig {
            id: None,
            name: "my-git-host".into(),
            kind: SyncProviderKind::Git,
            endpoint: Some(bare.path().to_str().unwrap().to_string()),
            make_default: false,
        };
        // Empty secret → anonymous/local remote (D-11 plaintext paths; no keychain credential).
        let provider = build(&config, token_provider(String::new()), true);
        assert!(provider.is_ok(), "git provider builds from a secret-free config (D-15/D-11)");
    }
}
