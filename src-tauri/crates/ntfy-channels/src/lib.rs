//! Notification channels for Lattice (LCC-17). One ntfy server, four channels, each one topic:
//!
//! - [`Notifications`] is the registry (server, channels, the two tracker settings). It lives in the Rust-only KV as JSON
//!   ([`Notifications::to_json`] / [`load`]), and [`load`] migrates the old single-topic `_fleet_alerts` config.
//! - [`notify`] is the one entry point every sender goes through: `notify(registry, channel, event, token, transport)`
//!   builds the request in the LCC-15 message format and hands it to a [`fleet_alerts::Transport`].
//! - [`macos`] generates the ntfy-macos `config.yml` from the registry, and writes it (keeping one `.bak`).
//!
//! No credential is ever part of any of this: the token is passed to `notify` at send time and never appears in a config file.

pub mod macos;
mod notify;
mod registry;

pub use notify::{build, channel_for, notify, simulate_blocked, Event, NotifyError, SimulatedStep};
pub use registry::{
    load, ChannelConfig, ChannelId, Channels, Notifications, Source, DEFAULT_PRIORITY_ATTENTION,
};
