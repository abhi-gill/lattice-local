//! `plugin_http` broker tests (05-08, D-05/D-06/D-07). The broker reuses `brain-client::netpolicy`
//! (`validate_endpoint`, `PinnedResolver`, `build_http_client`, `Policy::none`) so SSRF classes are
//! blocked and no redirect is auto-followed; a per-plugin `net.hosts` allow-list is enforced
//! deny>allow against the token's grants; manual redirects only ever reach an allow-listed host and
//! never carry `Authorization` across origins.

use brain_client::netpolicy::{build_http_client, ensure_ring_provider, PinnedResolver};
use plugin_host::http::{fetch, handle};
use plugin_host::{GrantRule, Grants, PluginError, TokenTable};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener};
use std::sync::{Arc, Mutex};

// ---- helpers ----

/// A grant table that allow-lists exactly `hosts` (no deny rules).
fn allow(hosts: &[&str]) -> Grants {
    Grants {
        allow: hosts.iter().map(|h| GrantRule::NetHost { host: (*h).to_string() }).collect(),
        deny: Vec::new(),
    }
}

fn req(method: &str, url: &str) -> Value {
    json!({ "method": method, "url": url, "headers": [], "body": null })
}

/// The production client factory: reuses `netpolicy::build_http_client` (PinnedResolver + Policy::none).
fn prod() -> impl Fn(bool) -> Result<reqwest::Client, PluginError> {
    |allow_private| build_http_client(allow_private).map_err(|_| PluginError::Io("client".into()))
}

/// A one-shot response the test server serves for a given connection.
#[derive(Clone)]
enum Reply {
    Redirect(String),
    Ok(String),
}

/// Minimal loopback HTTP/1.1 server. Serves `replies[i]` for the i-th connection (saturating at the
/// last), recording each request's header block so a test can assert what a hop actually sent.
fn start(replies: Vec<Reply>) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let recv = Arc::new(Mutex::new(Vec::<String>::new()));
    let recv2 = recv.clone();
    std::thread::spawn(move || {
        for (i, stream) in listener.incoming().enumerate() {
            let mut stream = match stream {
                Ok(s) => s,
                Err(_) => break,
            };
            let mut buf = Vec::new();
            let mut tmp = [0u8; 1024];
            loop {
                match stream.read(&mut tmp) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        buf.extend_from_slice(&tmp[..n]);
                        if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                            break;
                        }
                    }
                }
            }
            recv2.lock().unwrap().push(String::from_utf8_lossy(&buf).into_owned());
            let reply = replies.get(i).or_else(|| replies.last()).cloned();
            let resp = match reply {
                Some(Reply::Redirect(loc)) => format!(
                    "HTTP/1.1 302 Found\r\nLocation: {loc}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                ),
                Some(Reply::Ok(body)) => format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                ),
                None => "HTTP/1.1 500 Err\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string(),
            };
            let _ = stream.write_all(resp.as_bytes());
            let _ = stream.flush();
        }
    });
    (format!("http://{addr}"), recv)
}

// ---- allow-list (deny>allow) ----

#[tokio::test]
async fn non_allowlisted_host_denied() {
    let g = allow(&["example.com"]);
    let r = fetch(&g, &req("GET", "https://evil.com/"), prod()).await;
    assert!(matches!(r, Err(PluginError::Denied)), "a host not on the plugin's allow-list is denied");
}

#[tokio::test]
async fn unknown_token_denied() {
    let table = TokenTable::new();
    let r = handle(&table, "deadbeef", &req("GET", "https://example.com/")).await;
    assert!(matches!(r, Err(PluginError::Denied)), "an unknown/revoked token resolves to nothing => deny (D-05)");
}

// ---- SSRF classes blocked even when the host is allow-listed ----

#[tokio::test]
async fn metadata_ip_blocked() {
    let g = allow(&["169.254.169.254"]);
    let r = fetch(&g, &req("GET", "https://169.254.169.254/latest/meta-data/"), prod()).await;
    assert!(matches!(r, Err(PluginError::Denied)), "cloud metadata IP is always blocked by netpolicy");
}

#[tokio::test]
async fn mapped_ipv6_blocked() {
    let g = allow(&["::ffff:169.254.169.254"]);
    let r = fetch(&g, &req("GET", "https://[::ffff:169.254.169.254]/"), prod()).await;
    assert!(matches!(r, Err(PluginError::Denied)), "IPv4-mapped IPv6 metadata is blocked");
}

#[tokio::test]
async fn decimal_ip_blocked() {
    // url normalizes the decimal host 2852039166 => 169.254.169.254 (metadata); still blocked.
    let g = allow(&["169.254.169.254"]);
    let r = fetch(&g, &req("GET", "https://2852039166/"), prod()).await;
    assert!(matches!(r, Err(PluginError::Denied)), "decimal-form IP resolving to a forbidden class is blocked");
}

#[tokio::test]
async fn rebinding_blocked() {
    // A public name that (re)binds to a private address is refused at connect time by PinnedResolver.
    let g = allow(&["evil.example"]);
    let factory = |allow_private: bool| {
        ensure_ring_provider();
        let resolver = PinnedResolver::with_lookup(allow_private, |_| async {
            Ok(vec![SocketAddr::new(IpAddr::from([10, 0, 0, 5]), 0)])
        });
        reqwest::Client::builder()
            .dns_resolver(Arc::new(resolver))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| PluginError::Io("client".into()))
    };
    let r = fetch(&g, &req("GET", "https://evil.example/"), factory).await;
    assert!(r.is_err(), "DNS rebinding to a private address must fail the connection");
}

// ---- manual redirect handling ----

#[tokio::test]
async fn redirect_followed_same_origin_to_allowlisted() {
    // 302 to a relative path on the same (allow-listed) origin is followed manually.
    let (base, _recv) = start(vec![Reply::Redirect("/final".into()), Reply::Ok("final-body".into())]);
    let g = allow(&["127.0.0.1"]);
    let out = fetch(&g, &req("GET", &format!("{base}/start")), prod()).await.unwrap();
    assert_eq!(out["status"], 200);
    assert_eq!(out["body"], "final-body");
}

#[tokio::test]
async fn redirect_to_non_allowlisted_denied() {
    // 302 to a host NOT on the allow-list is refused (no open redirect).
    let (base, _recv) = start(vec![Reply::Redirect("https://not-granted.example/".into())]);
    let g = allow(&["127.0.0.1"]);
    let r = fetch(&g, &req("GET", &format!("{base}/go")), prod()).await;
    assert!(matches!(r, Err(PluginError::Denied)), "a redirect to a non-allow-listed host is denied");
}

#[tokio::test]
async fn redirect_to_blocked_class_revalidated() {
    // Even if BOTH hops are allow-listed, each hop is re-validated: the metadata target stays blocked.
    let (base, _recv) = start(vec![Reply::Redirect("https://169.254.169.254/".into())]);
    let g = allow(&["127.0.0.1", "169.254.169.254"]);
    let r = fetch(&g, &req("GET", &format!("{base}/go")), prod()).await;
    assert!(matches!(r, Err(PluginError::Denied)), "a redirect target is re-validated against netpolicy");
}

#[tokio::test]
async fn auth_header_not_forwarded_cross_host() {
    let (base2, recv2) = start(vec![Reply::Ok("landed".into())]);
    let (base1, _recv1) = start(vec![Reply::Redirect(format!("{base2}/final"))]);
    let g = allow(&["127.0.0.1"]);
    let request = json!({
        "method": "GET",
        "url": format!("{base1}/start"),
        "headers": [["Authorization", "Bearer SECRET"], ["X-Keep", "1"]],
        "body": null,
    });
    let out = fetch(&g, &request, prod()).await.unwrap();
    assert_eq!(out["status"], 200);
    assert_eq!(out["body"], "landed");

    let seen = recv2.lock().unwrap().join("\n").to_lowercase();
    assert!(!seen.contains("authorization"), "Authorization must be dropped across a cross-origin redirect");
    assert!(!seen.contains("secret"), "the bearer value must never reach the second origin");
    assert!(seen.contains("x-keep"), "non-auth headers are preserved on redirect");
}

// ---- response shape (Obsidian requestUrl) ----

#[tokio::test]
async fn allowlisted_request_returns_response_shape() {
    let (base, _recv) = start(vec![Reply::Ok("hello-body".into())]);
    let g = allow(&["127.0.0.1"]);
    let out = fetch(&g, &req("GET", &format!("{base}/x")), prod()).await.unwrap();
    assert_eq!(out["status"], 200);
    assert_eq!(out["body"], "hello-body");
    assert!(out["headers"].is_array(), "headers are returned as a [key, value] array");
}
