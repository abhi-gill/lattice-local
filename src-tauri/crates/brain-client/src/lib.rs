//! Generic N-brain MCP client (Phase 4): runtime-configured brains over rmcp, client role only.
#![forbid(unsafe_code)]

pub mod auth;
pub mod caps;
pub mod cc_client;
pub mod config;
pub mod dash;
pub mod dash_sync;
pub mod error;
pub mod fanout;
pub mod id;
pub mod netpolicy;
pub mod normalize;
pub mod oauth;
pub mod outbox;
pub mod preset;
pub mod public_info;
pub mod reads;
pub mod session;
pub mod store;
pub mod transport;
pub mod types;

pub use config::BrainConfig;
pub use error::BrainError;
pub use id::{BrainId, ReadScope, WriteTarget};
