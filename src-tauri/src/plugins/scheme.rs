//! S1 spike: the custom URI scheme loader for curated plugin code (Phase 5, plan 05-01; D-02, D-03,
//! D-12).
//!
//! The ONLY CSP-safe way to run plugin `main.js` under the shipping CSP (`script-src 'self'`, with
//! NO eval-enabling relaxation) is to serve it as a `<script src>` from a Rust custom URI scheme and
//! add `lattice-plugin:` to `script-src` (05-RESEARCH.md "Pattern 1: CJS wrapper, no eval"). The
//! handler re-hashes the served bytes against a pinned sha256 (D-12 strict pin) and serves the exact
//! CJS wrapper ONLY on an exact match; a mismatch (tampered / unpinned bytes) is refused with 403
//! before any byte reaches the webview (threat T-05-01-1). The scheme is NOT a Tauri command (D-03).
//!
//! This module's pure core (`serve_id` / `serve`) is unit-tested without a webview. The real-engine
//! proof (the bytes actually EXECUTE under the CSP in the system WKWebView) is the `e2e` app selftest
//! below, driven by `--plugin-selftest` — NOT Playwright, whose bundled WebKit differs (A9, Pitfall 1).

use vault_fs::{hex_sha256, VaultRoot};

/// Curated id of the spike's "good" fixture.
pub const SPIKE_OK_ID: &str = "spike-ok";
/// The spike's pinned plugin bytes (stand-in for a curated `main.js`). Executing this as a script
/// sets `window.__spikeRan = true`, which the selftest observes.
const SPIKE_OK_BYTES: &[u8] = b"window.__spikeRan = true;";
/// Strict sha256 pin of `SPIKE_OK_BYTES` (computed with `shasum -a 256`; D-12). Guarded by a test.
pub const SPIKE_OK_PIN: &str = "15391324de4374d539475f0d0217a3374bec7a4c190ce739fabce97d390342be";

/// Curated id whose on-"disk" bytes were modified after curation — hashes will NOT match the pin.
pub const SPIKE_TAMPER_ID: &str = "spike-tampered";
/// Mutated bytes for the tamper case; `hex_sha256` of these != `SPIKE_OK_PIN` ⇒ refused with 403.
const SPIKE_TAMPER_BYTES: &[u8] = b"window.__spikeRan = true; /* tampered */";

/// Outcome of a scheme request: an HTTP status plus the exact body (empty on refusal).
pub struct Served {
    pub status: u16,
    pub content_type: &'static str,
    pub body: Vec<u8>,
}

/// The exact CJS wrapper (D-02). Emitted ONLY for verified, hash-pinned bytes. No `eval`/`new
/// Function` — the wrapper is a plain function literal that arrives as a `<script>`.
fn wrapper(id: &str, bytes: &[u8]) -> Vec<u8> {
    let body = std::str::from_utf8(bytes).unwrap_or("");
    format!(
        "window.__latticeDefine(\"{id}\", function(module,exports,require,process,Buffer,global,setImmediate,__dirname,__filename){{ {body} }});\n//# sourceURL=lattice-plugin://{id}/main.js"
    )
    .into_bytes()
}

/// Core S1 rule (D-02, D-12): re-hash `bytes`; serve the CJS wrapper ONLY on an exact sha256 match
/// against `pin`, otherwise refuse with 403 and an empty body (bytes never reach the webview).
pub fn serve(id: &str, bytes: &[u8], pin: &str) -> Served {
    if hex_sha256(bytes) == pin {
        Served { status: 200, content_type: "application/javascript", body: wrapper(id, bytes) }
    } else {
        Served { status: 403, content_type: "text/plain", body: Vec::new() }
    }
}

/// Spike-local curated fixtures: id → (bytes present on "disk", pinned sha256).
fn fixture(id: &str) -> Option<(&'static [u8], &'static str)> {
    match id {
        SPIKE_OK_ID => Some((SPIKE_OK_BYTES, SPIKE_OK_PIN)),
        // Pinned to the SAME sha as spike-ok, but the "disk" bytes were tampered ⇒ mismatch ⇒ 403.
        SPIKE_TAMPER_ID => Some((SPIKE_TAMPER_BYTES, SPIKE_OK_PIN)),
        _ => None,
    }
}

/// Resolve and serve a curated id. Unknown ids (not in the curated manifest) are refused with 403.
pub fn serve_id(id: &str) -> Served {
    match fixture(id) {
        Some((bytes, pin)) => serve(id, bytes, pin),
        None => refused(),
    }
}

/// A 403 refusal with an empty body (no byte reaches the webview).
fn refused() -> Served {
    Served { status: 403, content_type: "text/plain", body: Vec::new() }
}

/// PRODUCTION resolver (D-02/D-03/D-12). Reads the INSTALLED bytes of a curated id from
/// `<vault>/.obsidian/plugins/<id>/main.js`, re-hashes them against the manifest pin from the
/// `plugin-host` crate, and serves the exact CJS wrapper ONLY on a match. Unknown id, missing or
/// tampered bytes => 403 and nothing served (threat T-05-05-2). This is the real loader that
/// replaces the S1 spike fixtures; it is NOT a Tauri command (D-03).
pub fn serve_installed(vault: &VaultRoot, id: &str) -> Served {
    let Some(plugin) = plugin_host::manifest::find(id) else {
        return refused(); // not in the curated, pinned set
    };
    let path = vault.path().join(".obsidian").join("plugins").join(id).join("main.js");
    match std::fs::read(&path) {
        Ok(bytes) => serve(id, &bytes, plugin.sha256_main),
        Err(_) => refused(),
    }
}

/// Register the production `lattice-plugin` custom URI scheme (D-02). The handler re-hashes the
/// installed bytes before serving; the CSP delta (`script-src 'self' lattice-plugin:`) was applied
/// in 05-04. Under `--features e2e` the S1 spike registers its own fixture-backed handler instead.
#[cfg(not(feature = "e2e"))]
pub fn register<R: tauri::Runtime>(builder: tauri::Builder<R>) -> tauri::Builder<R> {
    use tauri::{Manager, UriSchemeContext};
    builder.register_uri_scheme_protocol(
        "lattice-plugin",
        |ctx: UriSchemeContext<R>, request| {
            let path = request.uri().path().trim_start_matches('/').to_string();
            let id = path.strip_suffix("/main.js").unwrap_or("");
            let served = match ctx
                .app_handle()
                .try_state::<crate::state::VaultState>()
                .and_then(|v| v.get().ok())
            {
                Some(root) if !id.is_empty() => serve_installed(&root, id),
                _ => refused(),
            };
            tauri::http::Response::builder()
                .status(served.status)
                .header(
                    tauri::http::header::CONTENT_TYPE,
                    format!("{}; charset=utf-8", served.content_type),
                )
                .body(served.body)
                .unwrap()
        },
    )
}

/// Real-engine (system WKWebView) app selftest wiring. Compiled ONLY with `--features e2e`; never in
/// a release build (same discipline as the update selftest). Registers the `lattice-plugin` scheme
/// (the pinned loader) plus a `lattice-selftest` host scheme that serves a page whose meta CSP is the
/// shipping CSP + the `script-src 'self' lattice-plugin:` delta. The host page is a DISTINCT origin,
/// so the plugin `<script src>` only runs because of the delta — exactly the real scenario. DO NOT
/// edit tauri.conf.json here; the production CSP delta belongs to plan 05-04.
#[cfg(feature = "e2e")]
pub mod e2e {
    use super::*;
    use std::sync::Mutex;
    use tauri::{Builder, Manager, Runtime, UriSchemeContext};

    pub const SELFTEST_SCHEME: &str = "lattice-selftest";
    pub const PLUGIN_SCHEME: &str = "lattice-plugin";
    /// Curated id of the real plugin whose bundled Temporal fallback the W1 selftest proves (05-15).
    pub const PM_ID: &str = "project-manager";

    /// Env var pointing at the gitignored, hash-pinned project-manager `main.js` fixture. Set by
    /// `scripts/plugin-selftest.sh` ONLY when the fixture is present (fetched via --from-vault). When
    /// unset, the PM case is omitted entirely and `pass` does not require it (clean skip, D-12).
    pub const PM_FIXTURE_ENV: &str = "LATTICE_SELFTEST_PM_MAIN";

    /// True when the PM fixture path is configured (the selftest should include the PM Temporal case).
    pub fn pm_enabled() -> bool {
        std::env::var(PM_FIXTURE_ENV).is_ok()
    }

    /// Read the configured PM fixture bytes (None if unset/unreadable).
    fn pm_fixture_bytes() -> Option<Vec<u8>> {
        let path = std::env::var(PM_FIXTURE_ENV).ok()?;
        std::fs::read(path).ok()
    }

    /// Shipping CSP (src-tauri/tauri.conf.json) + the S1 delta on `script-src`. No eval relaxation.
    pub const SELFTEST_CSP: &str = "default-src 'self'; script-src 'self' lattice-plugin:; style-src 'self' 'unsafe-inline'; img-src 'self' data: asset:; font-src 'self'; connect-src ipc: http://ipc.localhost; object-src 'none'";

    /// Shared result slot: the scheme handler records what it served/refused and the JS-side report.
    #[derive(Default)]
    pub struct SpikeReport {
        /// handler returned 200 (verified) for `spike-ok`
        pub ok_served: bool,
        /// handler returned 403 (refused) for `spike-tampered`
        pub tamper_refused: bool,
        /// handler served the hash-pinned project-manager bytes (200) for the W1 Temporal case
        pub pm_served: bool,
        /// JSON the webview reported back via a `lattice-plugin:` report script
        pub js_report: Option<serde_json::Value>,
    }

    #[derive(Default)]
    pub struct SelftestChannel(pub Mutex<SpikeReport>);

    fn host_html() -> String {
        // All scripts are EXTERNAL (the shipping CSP has no 'unsafe-inline'); bootstrap.js is served
        // from 'self' (lattice-selftest), the plugin scripts from the cross-origin lattice-plugin:.
        // The PM script is appended ONLY when the fixture is configured (W1 Temporal case, 05-15).
        let pm_tag = if pm_enabled() {
            format!("<script src=\"lattice-plugin://localhost/{PM_ID}/main.js\"></script>")
        } else {
            String::new()
        };
        format!(
            "<!doctype html><html><head><meta http-equiv=\"Content-Security-Policy\" content=\"{csp}\"></head><body>\
<script src=\"lattice-selftest://localhost/bootstrap.js\"></script>\
<script src=\"lattice-plugin://localhost/{ok}/main.js\"></script>\
<script src=\"lattice-plugin://localhost/{tamper}/main.js\"></script>\
{pm_tag}\
</body></html>",
            csp = SELFTEST_CSP,
            ok = SPIKE_OK_ID,
            tamper = SPIKE_TAMPER_ID,
        )
    }

    // Defines __latticeDefine (invokes the factory so the pinned body actually executes), then after
    // a short delay reports the result back to Rust via a lattice-plugin: script request (allowed by
    // the SAME delta — no CSP widening). Served from 'self', so it loads without the delta.
    // __latticeDefine invokes each served factory so the pinned body actually executes under the CSP.
    // The spike bodies need no `require`; project-manager (W1) does exactly one top-level
    // `require("obsidian")`, so we hand it a universal stub (a Proxy that is callable/constructable and
    // answers every property with itself) — enough for PM's module-eval (class declarations extending
    // obsidian base classes + its bundled Temporal polyfill setup) to run. We DO NOT call onload: the
    // claim is only that PM INITIALISES in a Temporal-ABSENT engine via its bundled fallback without
    // throwing (pmRan === module.exports was set). `temporal: "absent"` proves the engine lacked native
    // Temporal, so the bundled fallback — not native Temporal — is what let module-eval succeed.
    const BOOTSTRAP_JS: &str = r#"
window.__defined = [];
window.__pmRan = false;
window.__pmErr = null;
var _obstub = new Proxy(function () {}, {
  get: function () { return _obstub; },
  apply: function () { return undefined; },
  construct: function () { return {}; }
});
window.__latticeDefine = function (id, factory) {
  window.__defined.push(id);
  var req = function (name) {
    if (name === "obsidian") return _obstub;
    throw new Error("require unsupported in selftest: " + name);
  };
  try {
    var module = { exports: {} };
    factory(module, module.exports, req, {}, {}, window, function () {}, "", "");
    if (id === "project-manager") window.__pmRan = module.exports != null;
  } catch (e) {
    window.__factoryErr = String(e);
    if (id === "project-manager") window.__pmErr = String(e);
  }
};
setTimeout(function () {
  var result = {
    spikeRan: window.__spikeRan === true,
    defined: window.__defined,
    factoryErr: window.__factoryErr || null,
    temporal: (typeof globalThis.Temporal === "undefined") ? "absent" : "present",
    pmRan: window.__pmRan === true,
    pmErr: window.__pmErr || null
  };
  var s = document.createElement("script");
  s.src = "lattice-plugin://localhost/__report__/r.js?d=" + encodeURIComponent(JSON.stringify(result));
  document.body.appendChild(s);
}, 1200);
"#;

    fn text_response(status: u16, ct: &str, body: Vec<u8>) -> tauri::http::Response<Vec<u8>> {
        tauri::http::Response::builder()
            .status(status)
            .header(tauri::http::header::CONTENT_TYPE, format!("{ct}; charset=utf-8"))
            .body(body)
            .unwrap()
    }

    /// Register both spike schemes on the builder. Call once at builder setup (lib.rs).
    pub fn register<R: Runtime>(builder: Builder<R>) -> Builder<R> {
        let builder = builder.register_uri_scheme_protocol(SELFTEST_SCHEME, |_ctx, request| {
            if request.uri().path().ends_with("bootstrap.js") {
                text_response(200, "application/javascript", BOOTSTRAP_JS.as_bytes().to_vec())
            } else {
                text_response(200, "text/html", host_html().into_bytes())
            }
        });

        builder.register_uri_scheme_protocol(PLUGIN_SCHEME, |ctx: UriSchemeContext<R>, request| {
            let path = request.uri().path().trim_start_matches('/').to_string();

            // Report channel: /__report__/r.js?d=<urlencoded-json>. Records the JS-side result.
            if path.starts_with("__report__") {
                let decoded = request
                    .uri()
                    .query()
                    .and_then(|q| q.split('&').find_map(|kv| kv.strip_prefix("d=")))
                    .map(percent_decode)
                    .unwrap_or_default();
                if let Some(ch) = ctx.app_handle().try_state::<SelftestChannel>() {
                    if let Ok(v) = serde_json::from_str::<serde_json::Value>(&decoded) {
                        ch.0.lock().unwrap().js_report = Some(v);
                    }
                }
                return text_response(204, "application/javascript", Vec::new());
            }

            // Plugin route: /<id>/main.js — the hash-pinned loader.
            let id = path.strip_suffix("/main.js").unwrap_or("");

            // W1 (05-15): the real project-manager bytes, re-hashed against the plugin-host manifest
            // pin (D-12) exactly like production. Fail-closed if the fixture is absent/tampered.
            if id == PM_ID {
                let served = match (pm_fixture_bytes(), plugin_host::manifest::find(PM_ID)) {
                    (Some(bytes), Some(p)) => serve(PM_ID, &bytes, p.sha256_main),
                    _ => refused(),
                };
                if let Some(ch) = ctx.app_handle().try_state::<SelftestChannel>() {
                    if served.status == 200 {
                        ch.0.lock().unwrap().pm_served = true;
                    }
                }
                return text_response(served.status, served.content_type, served.body);
            }

            let served = serve_id(id);
            if let Some(ch) = ctx.app_handle().try_state::<SelftestChannel>() {
                let mut r = ch.0.lock().unwrap();
                if id == SPIKE_OK_ID && served.status == 200 {
                    r.ok_served = true;
                }
                if id == SPIKE_TAMPER_ID && served.status == 403 {
                    r.tamper_refused = true;
                }
            }
            text_response(served.status, served.content_type, served.body)
        })
    }

    /// Minimal percent-decoder for the url-encoded JSON payload the webview sends.
    fn percent_decode(s: &str) -> String {
        let bytes = s.as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'%' && i + 2 < bytes.len() {
                if let (Some(a), Some(b)) = (hexval(bytes[i + 1]), hexval(bytes[i + 2])) {
                    out.push(a * 16 + b);
                    i += 3;
                    continue;
                }
            }
            out.push(bytes[i]);
            i += 1;
        }
        String::from_utf8_lossy(&out).into_owned()
    }

    fn hexval(b: u8) -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pin_matches_fixture_bytes() {
        // Guards against a wrong hardcoded pin: the pin MUST be sha256(SPIKE_OK_BYTES).
        assert_eq!(hex_sha256(SPIKE_OK_BYTES), SPIKE_OK_PIN);
    }

    #[test]
    fn serves_pinned_bytes_wrapped() {
        let s = serve_id(SPIKE_OK_ID);
        assert_eq!(s.status, 200);
        assert_eq!(s.content_type, "application/javascript");
        let body = String::from_utf8(s.body).unwrap();
        assert!(body.contains("window.__latticeDefine(\"spike-ok\""));
        assert!(body.contains("function(module,exports,require,process,Buffer,global,setImmediate,__dirname,__filename)"));
        assert!(body.contains("//# sourceURL=lattice-plugin://spike-ok/main.js"));
        // The pinned bytes are present verbatim inside the wrapper body.
        assert!(body.contains("window.__spikeRan = true;"));
    }

    #[test]
    fn refuses_tampered_bytes_with_403_and_no_wrapper() {
        let s = serve_id(SPIKE_TAMPER_ID);
        assert_eq!(s.status, 403);
        assert!(s.body.is_empty());
        // Critically: the wrapper is NEVER emitted for tampered bytes.
        let body = String::from_utf8(s.body).unwrap();
        assert!(!body.contains("__latticeDefine"));
    }

    #[test]
    fn refuses_unknown_id_with_403() {
        let s = serve_id("not-curated");
        assert_eq!(s.status, 403);
        assert!(s.body.is_empty());
    }

    #[test]
    fn serve_rejects_mismatch_against_pin() {
        // Direct hash-pin check: same id, bytes that do not hash to the pin ⇒ refused.
        let s = serve("spike-ok", b"something-else", SPIKE_OK_PIN);
        assert_eq!(s.status, 403);
        assert!(s.body.is_empty());
    }

    #[test]
    fn wrapper_contains_no_eval_constructs() {
        let body = String::from_utf8(serve_id(SPIKE_OK_ID).body).unwrap();
        assert!(!body.contains("eval("));
        assert!(!body.contains("new Function"));
    }

    // ---- Production resolver (manifest-backed, D-12). We cannot ship the confidential real bytes,
    // so these prove the FAIL-CLOSED paths; the 200 wrapper path is covered by `serve_*` above and
    // the `--features e2e` WKWebView selftest. ----

    fn vault_with_main(id: &str, bytes: &[u8]) -> (tempfile::TempDir, VaultRoot) {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join(".obsidian").join("plugins").join(id);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("main.js"), bytes).unwrap();
        let root = VaultRoot::new(d.path()).unwrap();
        (d, root)
    }

    #[test]
    fn serve_installed_refuses_unknown_id() {
        let d = tempfile::tempdir().unwrap();
        let root = VaultRoot::new(d.path()).unwrap();
        let s = serve_installed(&root, "not-curated");
        assert_eq!(s.status, 403);
        assert!(s.body.is_empty());
    }

    #[test]
    fn serve_installed_refuses_tampered_bytes() {
        // A curated id whose on-disk bytes do not hash to the pin => refused (D-12 fail-closed).
        let (_d, root) = vault_with_main("data-files-editor", b"// tampered, not the pinned bytes");
        let s = serve_installed(&root, "data-files-editor");
        assert_eq!(s.status, 403);
        assert!(s.body.is_empty());
        assert!(!String::from_utf8_lossy(&s.body).contains("__latticeDefine"));
    }

    #[test]
    fn serve_installed_refuses_missing_artifact() {
        let d = tempfile::tempdir().unwrap();
        let root = VaultRoot::new(d.path()).unwrap();
        let s = serve_installed(&root, "obsidian-git");
        assert_eq!(s.status, 403);
    }
}
