//! The channel registry and its storage format.

use fleet_alerts::{NtfyConfig, MAX_DEBOUNCE_S, MIN_DEBOUNCE_S};
use serde::{Deserialize, Serialize};

pub const DEFAULT_PRIORITY_ATTENTION: u8 = 4;
/// Longest topic ntfy accepts.
const TOPIC_MAX: usize = 64;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum ChannelId {
    Attention,
    Review,
    Status,
    Infra,
}

impl ChannelId {
    /// In display order.
    pub const ALL: [ChannelId; 4] = [
        ChannelId::Attention,
        ChannelId::Review,
        ChannelId::Status,
        ChannelId::Infra,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            ChannelId::Attention => "attention",
            ChannelId::Review => "review",
            ChannelId::Status => "status",
            ChannelId::Infra => "infra",
        }
    }

    pub fn parse(s: &str) -> Option<ChannelId> {
        ChannelId::ALL.into_iter().find(|c| c.as_str() == s)
    }

    /// The built-in topic name. A starting value only: the stored topic is what senders use.
    pub fn default_topic(self) -> String {
        format!("lattice-{}", self.as_str())
    }

    /// The default ntfy priority: attention 4, review 3, status 2, infra 2 (a failure on infra is sent at 4, attention failures at 5).
    pub fn default_priority(self) -> u8 {
        match self {
            ChannelId::Attention => DEFAULT_PRIORITY_ATTENTION,
            ChannelId::Review => 3,
            ChannelId::Status | ChannelId::Infra => 2,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ChannelConfig {
    pub enabled: bool,
    pub topic: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(default)]
pub struct Channels {
    pub attention: ChannelConfig,
    pub review: ChannelConfig,
    pub status: ChannelConfig,
    pub infra: ChannelConfig,
}

impl Default for Channels {
    fn default() -> Self {
        let off = |id: ChannelId| ChannelConfig {
            enabled: false,
            topic: id.default_topic(),
        };
        Channels {
            attention: off(ChannelId::Attention),
            review: off(ChannelId::Review),
            status: off(ChannelId::Status),
            infra: off(ChannelId::Infra),
        }
    }
}

impl Channels {
    pub fn get(&self, id: ChannelId) -> &ChannelConfig {
        match id {
            ChannelId::Attention => &self.attention,
            ChannelId::Review => &self.review,
            ChannelId::Status => &self.status,
            ChannelId::Infra => &self.infra,
        }
    }

    pub fn get_mut(&mut self, id: ChannelId) -> &mut ChannelConfig {
        match id {
            ChannelId::Attention => &mut self.attention,
            ChannelId::Review => &mut self.review,
            ChannelId::Status => &mut self.status,
            ChannelId::Infra => &mut self.infra,
        }
    }
}

/// The saved registry (the `_notifications` KV key). Every field has a default, so a hand-written
/// `{"server":"https://ntfy.example.org"}` is enough.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct Notifications {
    /// `https://host[:port][/path]`, or empty until one is saved.
    pub server: String,
    pub allow_private_network: bool,
    /// Blocked-agent tracker settings, kept from the old config; not shown in the panel.
    pub debounce_seconds: u64,
    pub alert_existing: bool,
    pub channels: Channels,
}

impl Default for Notifications {
    fn default() -> Self {
        Notifications {
            server: String::new(),
            allow_private_network: false,
            debounce_seconds: 60,
            alert_existing: true,
            channels: Channels::default(),
        }
    }
}

const SERVER_MAX: usize = 256;

impl Notifications {
    /// One validated destination for `id`: the saved server with the channel's topic. `Err` when no valid server is saved or
    /// the topic is bad. The message names no value.
    pub fn ntfy_config(&self, id: ChannelId) -> Result<NtfyConfig, String> {
        if self.server.is_empty() {
            return Err("save a server first".to_string());
        }
        let c = self.channels.get(id);
        NtfyConfig::new(&self.server, &c.topic, c.enabled).map_err(|e| e.to_string())
    }

    /// Everything that is filled in must be valid, even when disabled, so a saved registry can always be turned on.
    pub fn validate(&self) -> Result<(), String> {
        if self.server.len() > SERVER_MAX {
            return Err("invalid ntfy server: too long".to_string());
        }
        for id in ChannelId::ALL {
            let c = self.channels.get(id);
            if self.server.is_empty() {
                if c.enabled {
                    return Err("save a server first".to_string());
                }
                // a blank draft: only the topic's own shape is checked
                NtfyConfig::new("https://example.invalid", &c.topic, false)
                    .map_err(|e| e.to_string())?;
            } else {
                NtfyConfig::new(&self.server, &c.topic, c.enabled).map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    }

    /// Set the server (an empty string clears it; only allowed with every channel off). Returns the normalised result.
    pub fn with_server(&self, server: &str, allow_private_network: bool) -> Result<Self, String> {
        let mut next = self.clone();
        next.server = if server.is_empty() {
            String::new()
        } else {
            // normalise through the one parser (drops a trailing slash); the first topic stands in for the shape check
            NtfyConfig::new(server, &self.channels.attention.topic, false)
                .map_err(|e| e.to_string())?
                .server()
                .to_string()
        };
        next.allow_private_network = allow_private_network;
        next.validate()?;
        Ok(next)
    }

    pub fn with_channel(&self, id: ChannelId, enabled: bool, topic: &str) -> Result<Self, String> {
        let mut next = self.clone();
        *next.channels.get_mut(id) = ChannelConfig {
            enabled,
            topic: topic.to_string(),
        };
        next.validate()?;
        Ok(next)
    }

    /// At least one channel is on and a server is saved: the sender should run.
    pub fn any_enabled(&self) -> bool {
        !self.server.is_empty()
            && ChannelId::ALL
                .into_iter()
                .any(|id| self.channels.get(id).enabled)
    }

    pub fn debounce_clamped(&self) -> u64 {
        self.debounce_seconds.clamp(MIN_DEBOUNCE_S, MAX_DEBOUNCE_S)
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("the registry always encodes")
    }
}

/// Where [`load`] got the registry from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// Nothing saved: the defaults.
    Default,
    /// The `_notifications` key.
    Saved,
    /// Built from the old single-topic `_fleet_alerts` key. The caller saves it.
    Migrated,
}

/// The old single-topic config (`alerts::AlertsConfig` JSON, LCC-14/04).
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Legacy {
    enabled: bool,
    server: String,
    topic: String,
    debounce_seconds: u64,
    alert_existing: bool,
    allow_private_network: bool,
}

impl Default for Legacy {
    fn default() -> Self {
        Legacy {
            enabled: false,
            server: String::new(),
            topic: String::new(),
            debounce_seconds: 60,
            alert_existing: true,
            allow_private_network: false,
        }
    }
}

/// The status topic a migrated config gets: `<old topic>-status`, the old topic cut so the result stays within 64 characters.
/// It inherits the old topic's secrecy (and an ACL pattern like `<old>*`), where the published default `lattice-status` is guessable.
/// An old topic that is not `[A-Za-z0-9_-]` is not trusted as a base: the default is kept (the registry is invalid then anyway).
fn derived_status_topic(old: &str) -> String {
    const SUFFIX: &str = "-status";
    if !old
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return ChannelId::Status.default_topic();
    }
    let keep = TOPIC_MAX - SUFFIX.len();
    format!("{}{SUFFIX}", &old[..old.len().min(keep)])
}

/// Read the registry from the two KV values (`_notifications`, then the old `_fleet_alerts`).
///
/// Migration, when only the old key exists: the old topic becomes the attention topic and the old server, enabled flag,
/// debounce, alert-existing and private-network settings carry over. Cleared alerts used to share the one topic and now go to
/// the status channel, so status is switched on with attention, on the topic `<old topic>-status` (`lattice-status` only when
/// the old topic was empty), and nothing that was sent before goes quiet. The owner subscribes to that new topic. Review and infra stay off: nothing sent to them before. The old key is left untouched.
pub fn load(saved: Option<&str>, legacy: Option<&str>) -> Result<(Notifications, Source), String> {
    if let Some(text) = saved {
        let n: Notifications =
            serde_json::from_str(text).map_err(|_| "not valid JSON".to_string())?;
        return Ok((n, Source::Saved));
    }
    if let Some(text) = legacy {
        let old: Legacy = serde_json::from_str(text).map_err(|_| "not valid JSON".to_string())?;
        let mut n = Notifications {
            server: old.server,
            allow_private_network: old.allow_private_network,
            debounce_seconds: old.debounce_seconds,
            alert_existing: old.alert_existing,
            channels: Channels::default(),
        };
        if !old.topic.is_empty() {
            n.channels.status.topic = derived_status_topic(&old.topic);
            n.channels.attention.topic = old.topic;
        }
        n.channels.attention.enabled = old.enabled;
        n.channels.status.enabled = old.enabled;
        return Ok((n, Source::Migrated));
    }
    Ok((Notifications::default(), Source::Default))
}
