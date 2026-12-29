//! The bridge's alert settings, validated in one place: what the secret-free config in the app's KV turns into.

use crate::config::{ConfigError, NtfyConfig};
use crate::tracker::TrackerConfig;

/// Shortest and longest debounce window accepted, in seconds. A hand-edited `0` or `86400` is clamped, not trusted.
pub const MIN_DEBOUNCE_S: u64 = 10;
pub const MAX_DEBOUNCE_S: u64 = 3600;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlertSettings {
    pub ntfy: NtfyConfig,
    pub tracker: TrackerConfig,
    /// Allow a private or loopback ntfy address (self-hosted); the sender's address policy is the brains' one.
    pub allow_private_network: bool,
}

impl AlertSettings {
    pub fn new(
        enabled: bool,
        server: &str,
        topic: &str,
        debounce_seconds: u64,
        alert_existing: bool,
        allow_private_network: bool,
    ) -> Result<Self, ConfigError> {
        Ok(Self {
            ntfy: NtfyConfig::new(server, topic, enabled)?,
            tracker: TrackerConfig {
                debounce_ms: debounce_seconds.clamp(MIN_DEBOUNCE_S, MAX_DEBOUNCE_S) * 1000,
                alert_existing,
            },
            allow_private_network,
        })
    }
}
