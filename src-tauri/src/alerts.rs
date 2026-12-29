//! Notifications for the fleet bridge (LCC-14, LCC-17): blocked and cleared alerts go through the channel registry
//! (`ntfy-channels`) and its one `notify()` entry point, sent over ntfy.
//!
//! - Config: the secret-free, Rust-only KV key `_notifications` (the registry: server, four channels with their topics).
//!   The old single-topic key `_fleet_alerts` is migrated on first read (`ntfy_channels::load`): the old topic becomes the
//!   attention topic, and the old key is left in place. Missing or nothing enabled = no sender.
//! - Token: the OS keychain only, entry `ntfy:<server host>`, set through the existing `secret_set(kind, id, value)`.
//!   It is read at send time and registered with the log redactor.
//! - Sending never runs on the refresher thread: `observe` hands alerts to a worker over a channel. The worker uses the
//!   brains' HTTP client (pinned DNS and address policy, no redirects, ring TLS) and logs failures without the URL, the
//!   topic or the token. Blocked goes to the attention channel, cleared to status, the settings test to any channel.

use crate::commands::fleet::FleetSnapshot;
use crate::kv::KvStore;
use fleet_alerts::{
    Alert, AlertTracker, FleetReading, FnTransport, Request, SendError, TrackerConfig,
};
use ntfy_channels::{ChannelId, Event, Notifications, Source};
use secrets::{ExposeSecret, SecretKey, SecretStore};
use serde::Serialize;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::async_runtime::block_on;

/// Rust-only reserved KV keys (a leading `_` cannot be written or read by the webview).
pub const NOTIFICATIONS_KEY: &str = "_notifications";
/// The old single-topic config (LCC-14/04), read once for the migration and never deleted.
pub const LEGACY_ALERTS_KEY: &str = "_fleet_alerts";
/// Keychain `kind`; the `id` is the ntfy server's host.
pub const TOKEN_KIND: &str = "ntfy";
const SEND_TIMEOUT: Duration = Duration::from_secs(10);

/// The saved registry. Migrates the old single-topic config when only that exists (and saves the result, best effort).
/// `Err` only for stored text that is not valid JSON.
pub fn stored(kv: &KvStore) -> Result<Notifications, String> {
    let (n, source) = ntfy_channels::load(
        kv.get_internal(NOTIFICATIONS_KEY).as_deref(),
        kv.get_internal(LEGACY_ALERTS_KEY).as_deref(),
    )?;
    if source == Source::Migrated {
        let _ = kv.set_internal(NOTIFICATIONS_KEY, &n.to_json());
    }
    Ok(n)
}

/// The registry's own rules plus the brains' endpoint policy: no private or loopback literal unless the owner opted in.
pub fn validate(n: &Notifications) -> Result<(), String> {
    n.validate()?;
    if !n.server.is_empty() {
        brain_client::netpolicy::validate_endpoint(&n.server, n.allow_private_network)
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// `Ok(None)`: nothing configured or nothing enabled. `Err`: configured but unusable (the reason names no value).
fn load(kv: &KvStore) -> Result<Option<Notifications>, String> {
    let n = stored(kv)?;
    if !n.any_enabled() {
        return Ok(None);
    }
    validate(&n)?;
    Ok(Some(n))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelView {
    pub id: &'static str,
    pub enabled: bool,
    pub topic: String,
    pub default_topic: String,
    pub default_priority: u8,
}

/// What the settings UI sees: the registry plus two facts about the credential. The credential itself is never here.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NotificationsView {
    pub server: String,
    pub allow_private_network: bool,
    /// The keychain id (the server's host) the credential is stored under; `None` until a valid server is saved.
    pub credential_host: Option<String>,
    pub credential_set: bool,
    /// The sender is running (a server and at least one enabled channel, valid at the last save or startup).
    pub active: bool,
    /// Always four, in display order.
    pub channels: Vec<ChannelView>,
}

pub fn view(kv: &KvStore, store: &Arc<dyn SecretStore>, active: bool) -> NotificationsView {
    let n = stored(kv).unwrap_or_default();
    let credential_host = if n.server.is_empty() {
        None
    } else {
        n.ntfy_config(ChannelId::Attention)
            .ok()
            .map(|c| c.host().to_string())
            .filter(|h| SecretKey::new(TOKEN_KIND, h).is_ok())
    };
    let credential_set = credential_host
        .as_deref()
        .and_then(|h| SecretKey::new(TOKEN_KIND, h).ok())
        .is_some_and(|k| store.exists(&k).unwrap_or(false));
    let channels = ChannelId::ALL
        .into_iter()
        .map(|id| {
            let c = n.channels.get(id);
            ChannelView {
                id: id.as_str(),
                enabled: c.enabled,
                topic: c.topic.clone(),
                default_topic: id.default_topic(),
                default_priority: id.default_priority(),
            }
        })
        .collect();
    NotificationsView {
        server: n.server.clone(),
        allow_private_network: n.allow_private_network,
        credential_host,
        credential_set,
        active,
        channels,
    }
}

/// Validate and persist a registry. The caller then restarts the engine from the KV.
pub fn save(kv: &KvStore, n: &Notifications) -> Result<(), String> {
    validate(n)?;
    kv.set_internal(NOTIFICATIONS_KEY, &n.to_json())
        .map_err(|_| "could not save the settings".to_string())
}

#[derive(Serialize, Debug, PartialEq)]
pub struct TestOutcome {
    pub ok: bool,
    pub message: String,
}

/// Send one test message to `channel` with the saved server (even if the channel is off, so it can be tried before turning it
/// on). `Err`: no valid server saved. A send that fails is an `Ok` outcome with `ok: false`.
pub async fn run_test(
    kv: &KvStore,
    store: &Arc<dyn SecretStore>,
    registry: &redact::Registry,
    channel: ChannelId,
) -> Result<TestOutcome, String> {
    let n = stored(kv)?;
    validate(&n)?;
    let cfg = n.ntfy_config(channel)?;
    let token = read_token(store, registry, cfg.host());
    let request = ntfy_channels::build(&n, channel, &Event::Test, token.as_deref())
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "nothing to send".to_string())?;
    Ok(match send_one(n.allow_private_network, &request).await {
        Ok(()) => TestOutcome {
            ok: true,
            message: "Test alert sent".into(),
        },
        Err(e) => TestOutcome {
            ok: false,
            message: format!("Not sent: {e}"),
        },
    })
}

/// One step of the "Simulate blocked agent" check, as the panel shows it: the channel, whether it was sent, and a short reason.
#[derive(Serialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SimulatedOutcome {
    pub channel: &'static str,
    pub ok: bool,
    pub message: String,
}

/// The simulated fleet and agent. The "TEST" prefix keeps a simulated message apart from a real one on a phone.
const SIMULATED_FLEET: &str = "Lattice test";
const SIMULATED_AGENT: &str = "TEST simulated agent";

/// The "Simulate blocked agent" check: a real Blocked, then a real Cleared, through `notify()` on attention and status, with the
/// saved server and the stored credentials. A channel that is off sends nothing and its step says so. The sends wait on the
/// network, so they run on a blocking thread. `Err`: no valid server saved.
pub async fn run_simulated_blocked(
    kv: &KvStore,
    store: &Arc<dyn SecretStore>,
    registry: &redact::Registry,
) -> Result<Vec<SimulatedOutcome>, String> {
    let n = stored(kv)?;
    validate(&n)?;
    let (store, registry) = (store.clone(), registry.clone());
    tauri::async_runtime::spawn_blocking(move || {
        let token_for = |channel: ChannelId| {
            n.ntfy_config(channel)
                .ok()
                .and_then(|c| read_token(&store, &registry, c.host()))
        };
        let allow_private = n.allow_private_network;
        let transport = FnTransport(move |req: &Request| -> Result<(), SendError> {
            block_on(send_one(allow_private, req))
        });
        ntfy_channels::simulate_blocked(
            &n,
            SIMULATED_FLEET,
            SIMULATED_AGENT,
            &token_for,
            &transport,
        )
        .into_iter()
        .map(simulated_outcome)
        .collect::<Vec<SimulatedOutcome>>()
    })
    .await
    .map_err(|_| "the check did not finish".to_string())
}

fn simulated_outcome(step: ntfy_channels::SimulatedStep) -> SimulatedOutcome {
    let (ok, message) = match step.result {
        Ok(true) => (true, "sent".to_string()),
        Ok(false) => (false, "not sent: this channel is off".to_string()),
        Err(e) => (false, format!("not sent: {e}")),
    };
    SimulatedOutcome {
        channel: step.channel.as_str(),
        ok,
        message,
    }
}

/// POST one built request with the brains' HTTP client; only the status is read. The error text names no URL,
/// topic or credential.
async fn send_one(allow_private_network: bool, req: &Request) -> Result<(), SendError> {
    let client = brain_client::netpolicy::build_http_client(allow_private_network)
        .map_err(|_| SendError("client failed".into()))?;
    let mut call = client
        .post(&req.url)
        .timeout(SEND_TIMEOUT)
        .body(req.body.clone());
    for (name, value) in &req.headers {
        call = call.header(name.as_str(), value.as_str());
    }
    match call.send().await {
        Ok(resp) if resp.status().is_success() => Ok(()),
        Ok(resp) => Err(SendError(format!("HTTP {}", resp.status().as_u16()))),
        Err(e) if e.is_timeout() => Err(SendError("timeout".into())),
        Err(e) if e.is_connect() => Err(SendError("connect failed".into())),
        Err(_) => Err(SendError("request failed".into())),
    }
}

pub struct AlertEngine {
    tracker: Mutex<AlertTracker>,
    tx: Sender<Vec<Alert>>,
    started: Instant,
}

impl AlertEngine {
    /// Read the registry and start the sender thread. `None` when nothing is enabled or the registry is not usable.
    pub fn start(
        kv: &KvStore,
        store: Arc<dyn SecretStore>,
        registry: redact::Registry,
    ) -> Option<Arc<AlertEngine>> {
        let settings = match load(kv) {
            Ok(Some(s)) => s,
            Ok(None) => return None,
            Err(why) => {
                tracing::warn!("fleet alerts off: {why}");
                return None;
            }
        };
        let (tx, rx) = channel::<Vec<Alert>>();
        let tracker = AlertTracker::new(TrackerConfig {
            debounce_ms: settings.debounce_clamped() * 1000,
            alert_existing: settings.alert_existing,
        });
        std::thread::Builder::new()
            .name("fleet-alerts".into())
            .spawn(move || worker(rx, settings, store, registry))
            .ok()?;
        Some(Arc::new(AlertEngine {
            tracker: Mutex::new(tracker),
            tx,
            started: Instant::now(),
        }))
    }

    /// One tick from a successful fleet read.
    pub fn observe(&self, fleets: &[FleetSnapshot]) {
        let readings: Vec<FleetReading> = fleets
            .iter()
            .map(|f| {
                FleetReading::from_parts(
                    &f.name,
                    f.service_active && f.error.is_none(),
                    f.agents
                        .iter()
                        .map(|a| (a.name.as_str(), a.status.as_str())),
                )
            })
            .collect();
        self.tick(&readings);
    }

    /// One tick from a failed read (SSH down): every known fleet is marked failed, so nothing clears.
    pub fn observe_failed(&self, known: &[String]) {
        let readings: Vec<FleetReading> = known.iter().map(|n| FleetReading::failed(n)).collect();
        self.tick(&readings);
    }

    fn tick(&self, readings: &[FleetReading]) {
        let now_ms = self.started.elapsed().as_millis() as u64;
        let alerts = self
            .tracker
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .tick(now_ms, readings);
        if !alerts.is_empty() {
            let _ = self.tx.send(alerts);
        }
    }
}

/// The bearer token for this server, if one is stored. A host with `:` (IPv6) cannot be a keychain id: no token.
fn read_token(
    store: &Arc<dyn SecretStore>,
    registry: &redact::Registry,
    host: &str,
) -> Option<String> {
    let key = SecretKey::new(TOKEN_KIND, host).ok()?;
    let secret = store.get(&key).ok().flatten()?;
    let value = secret.expose_secret().to_string();
    registry.register(&value);
    Some(value)
}

fn worker(
    rx: Receiver<Vec<Alert>>,
    settings: Notifications,
    store: Arc<dyn SecretStore>,
    registry: redact::Registry,
) {
    // Built per send: alerts are rare, and one code path serves both the worker and the settings UI's test.
    let allow_private = settings.allow_private_network;
    let transport = FnTransport(move |req: &Request| -> Result<(), SendError> {
        block_on(send_one(allow_private, req))
    });
    while let Ok(alerts) = rx.recv() {
        for alert in alerts {
            let channel = ntfy_channels::channel_for(alert.kind);
            let token = settings
                .ntfy_config(channel)
                .ok()
                .and_then(|c| read_token(&store, &registry, c.host()));
            if let Err(why) = ntfy_channels::notify(
                &settings,
                channel,
                &Event::from(&alert),
                token.as_deref(),
                &transport,
            ) {
                tracing::warn!(
                    "ntfy alert for {}/{} not sent: {}",
                    alert.fleet,
                    alert.agent,
                    why
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use secrets::MemoryStore;

    fn kv_with(new: Option<&str>, legacy: Option<&str>) -> (tempfile::TempDir, KvStore) {
        let d = tempfile::tempdir().unwrap();
        let kv = KvStore::open(d.path()).unwrap();
        if let Some(j) = new {
            kv.set_internal(NOTIFICATIONS_KEY, j).unwrap();
        }
        if let Some(j) = legacy {
            kv.set_internal(LEGACY_ALERTS_KEY, j).unwrap();
        }
        (d, kv)
    }

    fn on(server: &str) -> Notifications {
        let mut n = Notifications::default().with_server(server, true).unwrap();
        for id in ChannelId::ALL {
            let t = n.channels.get(id).topic.clone();
            n = n.with_channel(id, true, &t).unwrap();
        }
        n
    }

    #[test]
    fn nothing_configured_or_nothing_enabled_is_off_without_an_error() {
        assert!(matches!(load(&kv_with(None, None).1), Ok(None)));
        let n = Notifications::default()
            .with_server("https://ntfy.example.org", false)
            .unwrap();
        assert!(matches!(
            load(&kv_with(Some(&n.to_json()), None).1),
            Ok(None)
        ));
    }

    #[test]
    fn bad_json_a_bad_server_a_bad_topic_and_a_private_address_are_errors_that_name_no_value() {
        for json in [
            "{not json",
            r#"{"server":"http://ntfy.example.org","channels":{"attention":{"enabled":true,"topic":"t"}}}"#,
            r#"{"server":"https://ntfy.example.org","channels":{"attention":{"enabled":true,"topic":"bad topic"}}}"#,
            r#"{"server":"https://10.0.0.5","channels":{"attention":{"enabled":true,"topic":"t"}}}"#,
        ] {
            let err = load(&kv_with(Some(json), None).1).unwrap_err();
            assert!(
                !err.contains("10.0.0.5") && !err.contains("bad topic"),
                "{err}"
            );
        }
    }

    /// The single-topic config of LCC-14/04 is migrated on first read: the old topic becomes the attention topic.
    #[test]
    fn the_old_single_topic_config_is_migrated_saved_and_left_in_place() {
        let old = r#"{"enabled":true,"server":"https://ntfy.example.org","topic":"my-alerts","debounceSeconds":120}"#;
        let (_d, kv) = kv_with(None, Some(old));
        let n = load(&kv).unwrap().unwrap();
        assert_eq!(n.channels.attention.topic, "my-alerts");
        assert!(n.channels.attention.enabled && n.channels.status.enabled);
        assert_eq!(n.debounce_seconds, 120);
        assert!(kv.get_internal(NOTIFICATIONS_KEY).is_some(), "saved");
        assert_eq!(kv.get_internal(LEGACY_ALERTS_KEY).as_deref(), Some(old));
        // a second read returns the saved registry, not a fresh migration
        assert_eq!(stored(&kv).unwrap(), n);
    }

    fn fleet(status: &str) -> crate::commands::fleet::FleetSnapshot {
        use crate::commands::fleet::{FleetAgent, FleetSnapshot};
        FleetSnapshot {
            name: "herd".into(),
            service_active: true,
            agents: vec![FleetAgent {
                name: "dev".into(),
                status: status.into(),
                title: String::new(),
                cwd: "/never/in/a/message".into(),
                pane_id: String::new(),
            }],
            ..Default::default()
        }
    }

    /// Has the marker arrived yet? ASCII case-insensitive: the marker is written the way the returned (lower-cased) requests
    /// are compared, while the wire text keeps its case ("Fleet: herd").
    fn marker_seen(seen: &[u8], marker: &str) -> bool {
        String::from_utf8_lossy(seen)
            .to_ascii_lowercase()
            .contains(&marker.to_ascii_lowercase())
    }

    #[test]
    fn the_marker_is_found_whatever_the_case_on_the_wire() {
        assert!(marker_seen(
            b"POST /t HTTP/1.1\r\n\r\nFleet: herd",
            "fleet: herd"
        ));
        assert!(marker_seen(b"x\r\n\r\nfleet: herd", "Fleet: Herd"));
        assert!(!marker_seen(
            b"POST /t HTTP/1.1\r\n\r\nFleet: he",
            "fleet: herd"
        ));
        assert!(!marker_seen(b"", "fleet: herd"));
    }

    /// One loopback server that answers `count` requests and returns them (lower-cased) when done.
    fn serve(count: usize, until: &'static str) -> (u16, std::thread::JoinHandle<Vec<String>>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let h = std::thread::spawn(move || {
            let mut all = Vec::new();
            for _ in 0..count {
                let (mut conn, _) = listener.accept().unwrap();
                conn.set_read_timeout(Some(Duration::from_secs(10)))
                    .unwrap();
                let mut seen = Vec::new();
                let mut buf = [0u8; 2048];
                while !marker_seen(&seen, until) {
                    let n = conn.read(&mut buf).unwrap();
                    assert!(n > 0, "connection closed before the body arrived");
                    seen.extend_from_slice(&buf[..n]);
                }
                conn.write_all(
                    b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
                )
                .unwrap();
                all.push(String::from_utf8_lossy(&seen).to_ascii_lowercase());
            }
            all
        });
        (port, h)
    }

    fn store_with_token(host: &str, token: &str) -> Arc<dyn SecretStore> {
        let store: Arc<dyn SecretStore> = Arc::new(MemoryStore::default());
        store
            .set(
                &SecretKey::new(TOKEN_KIND, host).unwrap(),
                secrets::SecretString::from(token.to_string()),
            )
            .unwrap();
        store
    }

    /// Engine, worker, `notify()`, the brains' HTTP client and the request builder, against a listener on loopback:
    /// blocked goes to the attention topic at priority 4, cleared (after the debounce) to the status topic at priority 2.
    #[test]
    fn blocked_posts_to_attention_and_cleared_to_status_with_the_stored_credential() {
        let (port, server) = serve(2, "fleet: herd");
        let mut n = on(&format!("http://127.0.0.1:{port}"));
        n.debounce_seconds = 10; // the shortest the crate accepts; the test drives time through `tick` below
        let (_d, kv) = kv_with(Some(&n.to_json()), None);
        let token = ["fixture", "bearer", "value"].join("-"); // built at run time: no secret-like literal
        let store = store_with_token("127.0.0.1", &token);
        let engine =
            AlertEngine::start(&kv, store, redact::Registry::default()).expect("alerts on");

        engine.observe(&[fleet("working")]);
        engine.observe(&[fleet("blocked")]);
        engine.observe(&[fleet("blocked")]); // still blocked: no second message
        let first = std::time::Instant::now();
        // cleared needs a full debounce window of not-blocked time observed by the tracker (10 s here)
        engine.observe(&[fleet("working")]);
        while first.elapsed() < Duration::from_secs(11) {
            std::thread::sleep(Duration::from_millis(500));
            engine.observe(&[fleet("working")]);
        }

        let requests = server.join().unwrap();
        assert!(
            requests[0].starts_with("post /lattice-attention http/1.1"),
            "{}",
            requests[0]
        );
        assert!(
            requests[0].contains("title: dev is blocked"),
            "{}",
            requests[0]
        );
        assert!(requests[0].contains("priority: 4"), "{}", requests[0]);
        assert!(requests[0].contains(&format!(
            "authorization: bearer {}",
            token.to_ascii_lowercase()
        )));
        assert!(!requests[0].contains("/never/in/a/message"));
        assert!(
            requests[1].starts_with("post /lattice-status http/1.1"),
            "{}",
            requests[1]
        );
        assert!(
            requests[1].contains("title: dev is working again"),
            "{}",
            requests[1]
        );
        assert!(requests[1].contains("priority: 2"), "{}", requests[1]);
    }

    fn cfg_view(kv: &KvStore) -> NotificationsView {
        let store: Arc<dyn SecretStore> = Arc::new(MemoryStore::default());
        view(kv, &store, false)
    }

    #[test]
    fn save_validates_persists_and_round_trips_through_the_view() {
        let (_d, kv) = kv_with(None, None);
        let v = cfg_view(&kv);
        assert_eq!(v.channels.len(), 4);
        assert_eq!(v.credential_host, None);
        assert!(v.server.is_empty());

        let n = on("https://ntfy.example.org/")
            .with_server("https://ntfy.example.org/", false)
            .unwrap();
        let n = n
            .with_channel(ChannelId::Review, true, "my-review")
            .unwrap();
        save(&kv, &n).unwrap();
        let v = cfg_view(&kv);
        assert_eq!(v.server, "https://ntfy.example.org");
        assert_eq!(v.credential_host.as_deref(), Some("ntfy.example.org"));
        assert_eq!(v.channels[1].topic, "my-review");
        assert_eq!(v.channels[0].default_priority, 4);

        let store = store_with_token("ntfy.example.org", "fixture-value");
        let v = view(&kv, &store, true);
        assert!(v.credential_set && v.active);
        let json = serde_json::to_string(&v).unwrap();
        assert!(
            json.contains(r#""credentialSet":true"#) && json.contains(r#""channels":["#),
            "{json}"
        );
        assert!(!json.contains("fixture-value"), "{json}");
    }

    #[test]
    fn save_rejects_a_private_address_without_the_opt_in_and_keeps_the_old_registry() {
        let (_d, kv) = kv_with(None, None);
        let good = Notifications::default()
            .with_server("https://ntfy.example.org", false)
            .unwrap();
        save(&kv, &good).unwrap();
        let mut bad = good.clone();
        bad.server = "https://10.0.0.5".into();
        assert!(save(&kv, &bad).is_err());
        assert_eq!(stored(&kv).unwrap(), good);
    }

    #[test]
    fn the_test_message_needs_a_saved_server_and_reports_a_send_failure_as_an_outcome() {
        let (_d, kv) = kv_with(None, None);
        let store: Arc<dyn SecretStore> = Arc::new(MemoryStore::default());
        let reg = redact::Registry::default();
        assert!(block_on(run_test(&kv, &store, &reg, ChannelId::Status)).is_err());

        // a loopback port nothing listens on
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let n = Notifications::default()
            .with_server(&format!("http://127.0.0.1:{port}"), true)
            .unwrap();
        save(&kv, &n).unwrap();
        let out = block_on(run_test(&kv, &store, &reg, ChannelId::Status)).unwrap();
        assert!(!out.ok);
        assert_eq!(out.message, "Not sent: connect failed");
    }

    #[test]
    fn the_test_message_goes_to_the_chosen_channel_even_when_it_is_off() {
        let (port, server) = serve(1, "channel will arrive");
        let n = Notifications::default()
            .with_server(&format!("http://127.0.0.1:{port}"), true)
            .unwrap()
            .with_channel(ChannelId::Infra, false, "my-infra")
            .unwrap();
        let (_d, kv) = kv_with(Some(&n.to_json()), None);
        let token = ["fixture", "bearer", "value"].join("-");
        let store = store_with_token("127.0.0.1", &token);
        let out = block_on(run_test(
            &kv,
            &store,
            &redact::Registry::default(),
            ChannelId::Infra,
        ))
        .unwrap();
        assert_eq!(
            out,
            TestOutcome {
                ok: true,
                message: "Test alert sent".into()
            }
        );
        let request = server.join().unwrap().remove(0);
        assert!(request.starts_with("post /my-infra http/1.1"), "{request}");
        assert!(request.contains("title: lattice test alert"), "{request}");
        assert!(request.contains("priority: 2"), "{request}");
        assert!(request.contains("infra channel"), "{request}");
        assert!(!out.message.contains(&token));
    }

    #[test]
    fn the_token_comes_from_the_keychain_entry_named_after_the_host() {
        let store: Arc<dyn SecretStore> = Arc::new(MemoryStore::default());
        let registry = redact::Registry::default();
        assert_eq!(read_token(&store, &registry, "ntfy.example.org"), None);
        let store = store_with_token("ntfy.example.org", "fixture-value");
        assert_eq!(
            read_token(&store, &registry, "ntfy.example.org").as_deref(),
            Some("fixture-value")
        );
        assert_eq!(read_token(&store, &registry, "other.example.org"), None);
        assert_eq!(read_token(&store, &registry, "[::1]"), None);
    }

}
