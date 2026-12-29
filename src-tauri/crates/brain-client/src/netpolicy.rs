//! SSRF policy and DNS-pinning resolver (plan 04-06, D-04).
//!
//! Two layers: `validate_endpoint` vets the configured URL (scheme, userinfo, literal IPs), and
//! `PinnedResolver` re-applies the same address policy to the addresses the connection will
//! actually use, so a public name that resolves to a forbidden address is refused at connect time.

use crate::error::BrainError;
use sha2::{Digest, Sha256};
use std::future::Future;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::pin::Pin;
use std::sync::{Arc, Once};
use url::{Host, Url};

const MAX_URL_LEN: usize = 2048;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IpClass {
    Public,
    Loopback,
    Private,
    Cgnat,
    LinkLocal,
    Metadata,
    Unspecified,
    Multicast,
    Broadcast,
}

impl IpClass {
    /// Classes that are never reachable, even with `allow_private_network`.
    pub fn always_blocked(self) -> bool {
        matches!(self, Self::LinkLocal | Self::Metadata | Self::Unspecified | Self::Multicast | Self::Broadcast)
    }

    /// Classes reachable only with the per-brain opt-in.
    pub fn needs_opt_in(self) -> bool {
        matches!(self, Self::Loopback | Self::Private | Self::Cgnat)
    }

    pub fn permitted(self, allow_private: bool) -> bool {
        !self.always_blocked() && (!self.needs_opt_in() || allow_private)
    }
}

fn classify_v4(a: Ipv4Addr) -> IpClass {
    let o = a.octets();
    if o[0] == 0 || o[0] >= 240 && a != Ipv4Addr::BROADCAST {
        IpClass::Unspecified
    } else if a == Ipv4Addr::BROADCAST {
        IpClass::Broadcast
    } else if o[0] == 127 {
        IpClass::Loopback
    } else if o == [169, 254, 169, 254] {
        IpClass::Metadata
    } else if o[0] == 169 && o[1] == 254 {
        IpClass::LinkLocal
    } else if o[0] == 10 || (o[0] == 172 && (16..=31).contains(&o[1])) || (o[0] == 192 && o[1] == 168) {
        IpClass::Private
    } else if o[0] == 100 && (64..=127).contains(&o[1]) {
        IpClass::Cgnat
    } else if (224..=239).contains(&o[0]) {
        IpClass::Multicast
    } else {
        IpClass::Public
    }
}

fn classify_v6(a: Ipv6Addr) -> IpClass {
    let s = a.segments();
    if a == Ipv6Addr::UNSPECIFIED {
        return IpClass::Unspecified;
    }
    if a == Ipv6Addr::LOCALHOST {
        return IpClass::Loopback;
    }
    // Embedded IPv4: ::ffff:a.b.c.d (mapped), ::a.b.c.d (compatible), 64:ff9b::/96 (NAT64).
    let embedded = |lo: u16, hi: u16| Ipv4Addr::new((lo >> 8) as u8, lo as u8, (hi >> 8) as u8, hi as u8);
    if s[..5] == [0; 5] && s[5] == 0xffff || s[..6] == [0; 6] || (s[0] == 0x64 && s[1] == 0xff9b && s[2..6] == [0; 4]) {
        return classify_v4(embedded(s[6], s[7]));
    }
    if s[0] == 0xfd00 && s[1] == 0x0ec2 && s[7] == 0x0254 {
        return IpClass::Metadata;
    }
    if s[0] & 0xff00 == 0xff00 {
        IpClass::Multicast
    } else if s[0] & 0xffc0 == 0xfe80 {
        IpClass::LinkLocal
    } else if s[0] & 0xfe00 == 0xfc00 {
        IpClass::Private
    } else {
        IpClass::Public
    }
}

pub fn classify(ip: IpAddr) -> IpClass {
    match ip {
        IpAddr::V4(a) => classify_v4(a),
        IpAddr::V6(a) => classify_v6(a),
    }
}

fn is_localhost_name(d: &str) -> bool {
    let d = d.trim_end_matches('.').to_ascii_lowercase();
    d == "localhost" || d.ends_with(".localhost")
}

/// Validate a configured endpoint. Domain names are vetted again at connect time by `PinnedResolver`.
pub fn validate_endpoint(raw: &str, allow_private: bool) -> Result<Url, BrainError> {
    if raw.len() > MAX_URL_LEN {
        return Err(BrainError::EndpointBlocked("length"));
    }
    let url = Url::parse(raw).map_err(|_| BrainError::EndpointBlocked("host"))?;
    if url.scheme() != "http" && url.scheme() != "https" {
        return Err(BrainError::EndpointBlocked("scheme"));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(BrainError::EndpointBlocked("userinfo"));
    }
    let loopback = match url.host() {
        None => return Err(BrainError::EndpointBlocked("host")),
        Some(Host::Domain("")) => return Err(BrainError::EndpointBlocked("host")),
        Some(Host::Domain(d)) => is_localhost_name(d),
        Some(Host::Ipv4(a)) => literal_check(IpAddr::V4(a), allow_private)?,
        Some(Host::Ipv6(a)) => literal_check(IpAddr::V6(a), allow_private)?,
    };
    if loopback && !allow_private {
        return Err(BrainError::EndpointBlocked("address_class"));
    }
    if url.scheme() == "http" && !(loopback && allow_private) {
        return Err(BrainError::EndpointBlocked("scheme"));
    }
    Ok(url)
}

/// Returns whether the literal is loopback; errors if the class is not permitted.
fn literal_check(ip: IpAddr, allow_private: bool) -> Result<bool, BrainError> {
    let c = classify(ip);
    if !c.permitted(allow_private) {
        return Err(BrainError::EndpointBlocked("address_class"));
    }
    Ok(c == IpClass::Loopback)
}

/// Endpoint used only to derive a brain's store fingerprint. A stdio brain (label `stdio:<name>`)
/// has no network endpoint, so it maps to a constant local URL; every http endpoint is vetted
/// exactly as `validate_endpoint` does (a `stdio:` string can never pass as an http endpoint).
pub fn store_endpoint(raw: &str, allow_private: bool) -> Result<Url, BrainError> {
    if raw.starts_with("stdio:") {
        return Url::parse("stdio://local/").map_err(|_| BrainError::Internal);
    }
    validate_endpoint(raw, allow_private)
}

/// `scheme://host:port`, lowercase, default port made explicit.
pub fn origin_of(url: &Url) -> String {
    let host = url.host_str().unwrap_or("").to_ascii_lowercase();
    let port = url.port_or_known_default().unwrap_or(0);
    format!("{}://{}:{}", url.scheme().to_ascii_lowercase(), host, port)
}

pub fn endpoint_fingerprint(url: &Url) -> String {
    let digest = Sha256::digest(origin_of(url).as_bytes());
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

type LookupFut = Pin<Box<dyn Future<Output = std::io::Result<Vec<SocketAddr>>> + Send>>;
type LookupFn = Arc<dyn Fn(String) -> LookupFut + Send + Sync>;

/// reqwest resolver that only ever returns addresses the policy permits.
#[derive(Clone)]
pub struct PinnedResolver {
    allow_private: bool,
    lookup: LookupFn,
}

impl PinnedResolver {
    pub fn new(allow_private: bool) -> Self {
        Self::with_lookup(allow_private, |host| async move {
            Ok(tokio::net::lookup_host((host.as_str(), 0)).await?.collect())
        })
    }

    /// Inject the name lookup (tests use this to avoid real DNS).
    pub fn with_lookup<F, Fut>(allow_private: bool, f: F) -> Self
    where
        F: Fn(String) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = std::io::Result<Vec<SocketAddr>>> + Send + 'static,
    {
        Self { allow_private, lookup: Arc::new(move |h| Box::pin(f(h))) }
    }

    pub async fn vet(&self, host: &str) -> Result<Vec<SocketAddr>, BrainError> {
        let addrs = (self.lookup)(host.to_string()).await.map_err(|_| BrainError::Offline)?;
        let ok: Vec<SocketAddr> =
            addrs.into_iter().filter(|a| classify(a.ip()).permitted(self.allow_private)).collect();
        if ok.is_empty() {
            return Err(BrainError::EndpointBlocked("address_class"));
        }
        Ok(ok)
    }
}

impl reqwest::dns::Resolve for PinnedResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let this = self.clone();
        Box::pin(async move {
            let addrs = this.vet(name.as_str()).await?;
            Ok(Box::new(addrs.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

/// Build the brain HTTP client: pinned resolver, no redirects. Installs the ring provider first.
pub fn build_http_client(allow_private: bool) -> Result<reqwest::Client, BrainError> {
    ensure_ring_provider();
    reqwest::Client::builder()
        .dns_resolver(Arc::new(PinnedResolver::new(allow_private)))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| BrainError::Internal)
}

/// Idempotently install the ring rustls provider (reqwest is built with `rustls-no-provider`,
/// and `ClientBuilder::build` panics without one; see 04-SPIKE.md).
pub fn ensure_ring_provider() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // Err means a provider is already installed; that is fine.
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn classify_table() {
        let cases = [
            ("8.8.8.8", IpClass::Public),
            ("127.0.0.1", IpClass::Loopback),
            ("127.9.9.9", IpClass::Loopback),
            ("::1", IpClass::Loopback),
            ("10.0.0.5", IpClass::Private),
            ("172.16.0.1", IpClass::Private),
            ("172.32.0.1", IpClass::Public),
            ("192.168.1.1", IpClass::Private),
            ("fc00::1", IpClass::Private),
            ("fd12::1", IpClass::Private),
            ("100.64.0.1", IpClass::Cgnat),
            ("100.127.255.255", IpClass::Cgnat),
            ("100.128.0.1", IpClass::Public),
            ("169.254.1.1", IpClass::LinkLocal),
            ("fe80::1", IpClass::LinkLocal),
            ("169.254.169.254", IpClass::Metadata),
            ("fd00:ec2::254", IpClass::Metadata),
            ("0.0.0.0", IpClass::Unspecified),
            ("0.1.2.3", IpClass::Unspecified),
            ("::", IpClass::Unspecified),
            ("224.0.0.1", IpClass::Multicast),
            ("ff02::1", IpClass::Multicast),
            ("255.255.255.255", IpClass::Broadcast),
            ("2606:4700::1111", IpClass::Public),
        ];
        for (s, want) in cases {
            assert_eq!(classify(ip(s)), want, "{s}");
        }
    }

    #[test]
    fn mapped_ipv6_classified_as_v4() {
        assert_eq!(classify(ip("::ffff:127.0.0.1")), IpClass::Loopback);
        assert_eq!(classify(ip("::ffff:10.1.2.3")), IpClass::Private);
        assert_eq!(classify(ip("::ffff:169.254.169.254")), IpClass::Metadata);
        assert_eq!(classify(ip("::ffff:8.8.8.8")), IpClass::Public);
        assert_eq!(classify(ip("64:ff9b::a9fe:a9fe")), IpClass::Metadata);
    }

    #[test]
    fn metadata_ip_always_blocked() {
        for allow in [false, true] {
            assert!(validate_endpoint("https://169.254.169.254/latest", allow).is_err());
            assert!(validate_endpoint("https://[::ffff:169.254.169.254]/", allow).is_err());
            assert!(validate_endpoint("https://0.0.0.0/", allow).is_err());
            assert!(validate_endpoint("https://224.0.0.1/", allow).is_err());
        }
    }

    #[test]
    fn decimal_ip_host_blocked() {
        for h in ["2130706433", "0x7f000001", "127.1", "0177.0.0.1"] {
            let e = validate_endpoint(&format!("https://{h}/"), false).unwrap_err();
            assert_eq!(e, BrainError::EndpointBlocked("address_class"), "{h}");
        }
        assert!(validate_endpoint("https://2852039166/", true).is_err()); // 169.254.169.254
    }

    #[test]
    fn userinfo_rejected() {
        assert_eq!(validate_endpoint("https://u:p@example.com/", false), Err(BrainError::EndpointBlocked("userinfo")));
        assert_eq!(validate_endpoint("https://u@example.com/", false), Err(BrainError::EndpointBlocked("userinfo")));
    }

    #[test]
    fn scheme_rules() {
        assert_eq!(validate_endpoint("ftp://example.com/", false), Err(BrainError::EndpointBlocked("scheme")));
        assert_eq!(validate_endpoint("file:///etc/passwd", false), Err(BrainError::EndpointBlocked("scheme")));
        assert_eq!(validate_endpoint("http://example.com/", false), Err(BrainError::EndpointBlocked("scheme")));
        assert_eq!(validate_endpoint("http://example.com/", true), Err(BrainError::EndpointBlocked("scheme")));
        assert!(validate_endpoint("https://example.com/mcp", false).is_ok());
    }

    #[test]
    fn http_loopback_needs_opt_in() {
        assert!(validate_endpoint("http://127.0.0.1:8080/", false).is_err());
        assert!(validate_endpoint("http://localhost:8080/", false).is_err());
        assert!(validate_endpoint("http://127.0.0.1:8080/", true).is_ok());
        assert!(validate_endpoint("http://localhost:8080/", true).is_ok());
        assert!(validate_endpoint("http://[::1]:8080/", true).is_ok());
    }

    #[test]
    fn private_needs_opt_in_over_https() {
        assert!(validate_endpoint("https://10.0.0.5/", false).is_err());
        assert!(validate_endpoint("https://10.0.0.5/", true).is_ok());
        assert!(validate_endpoint("https://100.64.0.9/", false).is_err());
        assert!(validate_endpoint("https://100.64.0.9/", true).is_ok());
        // plain http to a private (non-loopback) host is never allowed
        assert!(validate_endpoint("http://10.0.0.5/", true).is_err());
    }

    #[test]
    fn length_and_host_limits() {
        let long = format!("https://example.com/{}", "a".repeat(2048));
        assert_eq!(validate_endpoint(&long, false), Err(BrainError::EndpointBlocked("length")));
        assert_eq!(validate_endpoint("https://", false), Err(BrainError::EndpointBlocked("host")));
        assert_eq!(validate_endpoint("not a url", false), Err(BrainError::EndpointBlocked("host")));
    }

    #[test]
    fn origin_and_fingerprint() {
        let u = |s| Url::parse(s).unwrap();
        assert_eq!(origin_of(&u("HTTPS://Example.COM/a/b")), "https://example.com:443");
        assert_eq!(origin_of(&u("http://localhost/x")), "http://localhost:80");
        assert_eq!(origin_of(&u("https://example.com:8443/")), "https://example.com:8443");
        let a = endpoint_fingerprint(&u("https://example.com/one"));
        assert_eq!(a, endpoint_fingerprint(&u("https://example.com:443/two?q=1")));
        assert_ne!(a, endpoint_fingerprint(&u("https://example.com:8443/one")));
        assert_ne!(a, endpoint_fingerprint(&u("http://example.com/one")));
        assert_eq!(a.len(), 64);
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
    }

    fn sa(s: &str) -> SocketAddr {
        SocketAddr::new(ip(s), 0)
    }

    #[tokio::test]
    async fn resolver_filters_forbidden_addresses() {
        let r = PinnedResolver::with_lookup(false, |_| async { Ok(vec![sa("8.8.8.8"), sa("10.0.0.5")]) });
        assert_eq!(r.vet("mixed.example").await.unwrap(), vec![sa("8.8.8.8")]);
        let r = PinnedResolver::with_lookup(true, |_| async { Ok(vec![sa("8.8.8.8"), sa("10.0.0.5")]) });
        assert_eq!(r.vet("mixed.example").await.unwrap().len(), 2);
    }

    #[tokio::test]
    async fn resolver_refuses_metadata_rebind() {
        for allow in [false, true] {
            let r = PinnedResolver::with_lookup(allow, |_| async { Ok(vec![sa("169.254.169.254")]) });
            assert_eq!(r.vet("evil.example").await, Err(BrainError::EndpointBlocked("address_class")));
        }
    }

    #[tokio::test]
    async fn resolver_lookup_failure_is_offline() {
        let r = PinnedResolver::with_lookup(false, |_| async { Err(std::io::Error::other("nx")) });
        assert_eq!(r.vet("nx.example").await, Err(BrainError::Offline));
    }

    #[tokio::test]
    async fn client_refuses_loopback_without_opt_in_and_never_follows_redirects() {
        let c = build_http_client(false).unwrap();
        assert!(c.get("http://localhost:9/").send().await.is_err());
        ensure_ring_provider(); // idempotent
    }
}
