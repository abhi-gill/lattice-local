//! Blocked-agent alerts for the fleet bridge: when an agent becomes `blocked`, one ntfy message; when it
//! clears, one more. Pure logic, no I/O and no dependency on the tauri crate:
//!
//! - [`AlertTracker`] turns one fleet snapshot per tick into the alerts to send (debounced, no false clears).
//! - [`NtfyConfig`] is the validated, secret-free destination (server, topic, enabled).
//! - [`build_request`] turns an [`Alert`] into the exact HTTP request, and [`dispatch`] hands requests to a
//!   [`Transport`]. The real sender is the bridge's job (LCC-14); tests use a fake.
//!
//! The ntfy token is never part of the config: it is passed at request-build time, never printed.

mod config;
mod request;
mod settings;
mod tracker;

pub use config::{ConfigError, NtfyConfig};
pub use request::{
    alert_message, assemble_request, build_request, build_test_request, clean_text, dispatch,
    BuildError, DispatchReport, FnTransport, Request, SendError, Transport,
};
pub use settings::{AlertSettings, MAX_DEBOUNCE_S, MIN_DEBOUNCE_S};
pub use tracker::{
    AgentObservation, Alert, AlertKind, AlertTracker, FleetReading, TrackerConfig,
    DEFAULT_DEBOUNCE_MS,
};
