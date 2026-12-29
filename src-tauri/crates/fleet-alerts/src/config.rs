//! `NtfyConfig`: where alerts go. Validated on construction so an invalid value can't exist.

use std::fmt;

/// Longest topic ntfy accepts.
const TOPIC_MAX: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigError {
    /// Empty, too long, or a character outside `[A-Za-z0-9_-]`.
    Topic,
    /// Not a plain `https://host[:port][/path]` (or `http://` to loopback).
    Server(&'static str),
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConfigError::Topic => write!(
                f,
                "topic must be 1-{TOPIC_MAX} characters of A-Z a-z 0-9 _ -"
            ),
            ConfigError::Server(why) => write!(f, "invalid ntfy server: {why}"),
        }
    }
}

impl std::error::Error for ConfigError {}

/// Server and topic of the ntfy destination. No token: it is passed at send time (keychain only).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NtfyConfig {
    server: String,
    topic: String,
    enabled: bool,
}

impl NtfyConfig {
    /// `server` is `https://host[:port][/path]`; `http://` is accepted only for `localhost`, `127.0.0.1`
    /// and `[::1]`. No userinfo, query or fragment. A trailing `/` is dropped. `topic` is `[A-Za-z0-9_-]{1,64}`.
    pub fn new(server: &str, topic: &str, enabled: bool) -> Result<Self, ConfigError> {
        Ok(Self {
            server: normalize_server(server)?,
            topic: validate_topic(topic)?,
            enabled,
        })
    }

    pub fn server(&self) -> &str {
        &self.server
    }

    pub fn topic(&self) -> &str {
        &self.topic
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// The server's host without scheme, port or path (`ntfy.example.org`; `[::1]` for IPv6 loopback). It names the
    /// keychain entry that holds the bearer token for this server.
    pub fn host(&self) -> &str {
        let rest = self
            .server
            .split_once("://")
            .map_or(self.server.as_str(), |(_, r)| r);
        let authority = rest.split('/').next().unwrap_or(rest);
        if authority.starts_with('[') {
            return authority
                .split_once(']')
                .map_or(authority, |(h, _)| &authority[..h.len() + 1]);
        }
        authority.split(':').next().unwrap_or(authority)
    }

    /// The URL a message is POSTed to: `<server>/<topic>`.
    pub fn url(&self) -> String {
        format!("{}/{}", self.server, self.topic)
    }
}

fn validate_topic(topic: &str) -> Result<String, ConfigError> {
    let ok = !topic.is_empty()
        && topic.len() <= TOPIC_MAX
        && topic
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    if ok {
        Ok(topic.to_string())
    } else {
        Err(ConfigError::Topic)
    }
}

fn normalize_server(server: &str) -> Result<String, ConfigError> {
    let (secure, rest) = if let Some(r) = server.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = server.strip_prefix("http://") {
        (false, r)
    } else {
        return Err(ConfigError::Server("must start with https://"));
    };
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    let (host, port) = split_host_port(authority)?;
    if !secure && !is_loopback(host) {
        return Err(ConfigError::Server("http:// is only allowed for loopback"));
    }
    if let Some(p) = port {
        // All ASCII digits: `parse` alone would accept a leading `+`.
        let n: u32 = if p.bytes().all(|b| b.is_ascii_digit()) {
            p.parse().map_err(|_| ConfigError::Server("bad port"))?
        } else {
            return Err(ConfigError::Server("bad port"));
        };
        if p.len() > 5 || !(1..=65535).contains(&n) {
            return Err(ConfigError::Server("bad port"));
        }
    }
    let path = path.trim_end_matches('/');
    if !path
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"._~/-".contains(&b))
        || path.contains("//")
    {
        return Err(ConfigError::Server(
            "path has characters outside A-Za-z0-9 . _ ~ / -",
        ));
    }
    let scheme = if secure { "https" } else { "http" };
    let port = port.map(|p| format!(":{p}")).unwrap_or_default();
    Ok(format!("{scheme}://{host}{port}{path}"))
}

/// Split `host`, `host:port`, `[v6]` or `[v6]:port`. Rejects userinfo, whitespace and anything else odd.
fn split_host_port(authority: &str) -> Result<(&str, Option<&str>), ConfigError> {
    if let Some(rest) = authority.strip_prefix('[') {
        let end = rest
            .find(']')
            .ok_or(ConfigError::Server("unterminated [ in host"))?;
        let host = &authority[..end + 2];
        if host != "[::1]" {
            // The only IPv6 literal accepted is loopback; a public one would need https and real validation.
            return Err(ConfigError::Server(
                "only [::1] is accepted as an IPv6 host",
            ));
        }
        let after = &rest[end + 1..];
        return match after {
            "" => Ok((host, None)),
            _ => match after.strip_prefix(':') {
                Some(p) if !p.is_empty() => Ok((host, Some(p))),
                _ => Err(ConfigError::Server("bad port")),
            },
        };
    }
    let (host, port) = match authority.split_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (authority, None),
    };
    let host_ok = !host.is_empty()
        && host.len() <= 253
        && !host.starts_with(['.', '-'])
        && !host.ends_with(['.', '-'])
        && !host.contains("..")
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-');
    if !host_ok {
        return Err(ConfigError::Server("bad host"));
    }
    if matches!(port, Some("")) {
        return Err(ConfigError::Server("bad port"));
    }
    Ok((host, port))
}

fn is_loopback(host: &str) -> bool {
    matches!(host, "localhost" | "127.0.0.1" | "[::1]")
}
