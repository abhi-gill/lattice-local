//! sync-core — per-device version vectors, conflict engine (lossless conflict copies), the
//! `SyncProvider` trait, the custom + git providers, and the two-machine test harness (D-01/D-03/
//! D-11/D-14). Reuses the tree's reqwest 0.13 (D-02).
//!
//! This plan (03-02) defines the contracts only: the shared types, the version-vector comparison
//! logic (pure, implemented + unit-tested here), and the `SyncProvider` trait. Engine and provider
//! bodies land in later plans.

pub mod apply;
pub mod conflict;
pub mod e2e_sync;
pub mod engine;
pub mod error;
pub mod manifest;
pub mod naming;
pub mod provider;
pub mod providers;
pub mod surface;
pub mod types;
pub mod vv;

pub use apply::{apply_remote, content_hash_hex};
pub use conflict::{conflict_name, now_timestamp, write_conflict_copy};
pub use e2e_sync::E2eSync;
pub use engine::{LocalChange, ReconcileOutcome, SyncEngine, SyncStep};
pub use error::SyncError;
pub use manifest::{Manifest, ManifestEntry};
pub use naming::{conflict_copy_name, device_short, CONFLICT_INFIX, DEVICE_SHORT_LEN};
pub use provider::{RemoteChange, SyncCursor, SyncProvider};
pub use providers::{
    create_account_and_token, CustomBackendProvider, GitCredentials, GitProvider, TokenProvider,
};
pub use surface::{
    ConflictEntry, E2eStatus, SyncEvent, SyncProviderConfig, SyncProviderKind, SyncProviderSummary,
    SyncRunReport, SyncStatus,
};
pub use types::{ContentHash, DeviceId, FileId};
pub use vv::{VersionVector, VvOrder};
