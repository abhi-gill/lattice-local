//! CI-only headless drivers for the update-loop E2E. Compiled only with `--features e2e`;
//! release builds never contain this module (plan 11 asserts the feature is absent).
//!
//! `--update-selftest`: runs the SAME `update::run_apply` path as the shipped `update_apply`
//! command, writes a JSON result to `LATTICE_SELFTEST_OUT`, then exits. (The harness relaunches
//! the installed app with `--report-version`; we exit rather than `restart()` because restart
//! would re-run this same argv and loop.)
//! `--report-version`: writes `{ "version": ... }` to `LATTICE_VERSION_OUT` and exits.

use crate::commands::update::{classify_update_error, run_apply, UpdateOutcome};
use serde::Serialize;
use tauri::{AppHandle, Manager};

/// Result of the S1 plugin-loader selftest (plan 05-01). Written to `LATTICE_SELFTEST_OUT` as JSON;
/// `scripts/plugin-selftest.sh` reads `pass` to decide the process-level pass/fail.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginSelftestResult {
    /// Overall S1 verdict: pinned script executed under the CSP AND tampered bytes were refused.
    pub pass: bool,
    /// `window.__spikeRan === true` — the pinned bytes executed as a script under the CSP.
    pub spike_ran: bool,
    /// ids for which `__latticeDefine` was called (should be exactly `["spike-ok"]`).
    pub defined: Vec<String>,
    /// handler served the verified `spike-ok` bytes (200).
    pub ok_served: bool,
    /// handler refused the tampered `spike-tampered` bytes (403, no execution).
    pub tamper_refused: bool,
    /// `globalThis.Temporal` presence in the system WKWebView (expected `absent`).
    pub temporal: String,
    /// W1 (05-15): the project-manager Temporal case was included (its fixture was configured).
    pub pm_enabled: bool,
    /// W1: the hash-pinned PM bytes were served (200) under the CSP.
    pub pm_served: bool,
    /// W1: PM's bundled Temporal fallback let its module-eval complete (module.exports set) in the
    /// Temporal-ABSENT engine without throwing.
    pub pm_ran: bool,
    /// W1: PM's module-eval error, if any (null on success).
    pub pm_err: Option<String>,
    /// the exact CSP proven (shipping + the `script-src 'self' lattice-plugin:` delta).
    pub csp: String,
    pub error: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SelftestResult {
    pub outcome: UpdateOutcome,
    pub from_version: String,
    pub to_version: Option<String>,
    pub error: Option<String>,
}

fn write_out(var: &str, json: &impl Serialize) {
    if let Ok(path) = std::env::var(var) {
        if let Ok(text) = serde_json::to_string(json) {
            let _ = std::fs::write(path, text);
        }
    }
}

pub fn maybe_run(app: &AppHandle) {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--report-version") {
        hide_main(app);
        write_out(
            "LATTICE_VERSION_OUT",
            &serde_json::json!({ "version": app.package_info().version.to_string() }),
        );
        app.exit(0);
        return;
    }
    if args.iter().any(|a| a == "--plugin-selftest") {
        run_plugin_selftest(app);
        return;
    }
    if args.iter().any(|a| a == "--ui-snapshot") {
        run_ui_snapshot(app);
        return;
    }
    if args.iter().any(|a| a == "--update-selftest") {
        hide_main(app);
        let handle = app.clone();
        tauri::async_runtime::spawn(async move {
            let from = handle.package_info().version.to_string();
            let result = match run_apply(&handle).await {
                Ok(true) => SelftestResult { outcome: UpdateOutcome::Updated, from_version: from, to_version: None, error: None },
                Ok(false) => SelftestResult { outcome: UpdateOutcome::NoUpdate, from_version: from, to_version: None, error: None },
                Err(e) => {
                    let msg = e.to_string();
                    SelftestResult { outcome: classify_update_error(&msg), from_version: from, to_version: None, error: Some(msg) }
                }
            };
            write_out("LATTICE_SELFTEST_OUT", &result);
            handle.exit(0);
        });
    }
}

/// S1 app selftest (plan 05-01): open a hidden window whose meta CSP is the shipping CSP + the
/// `script-src 'self' lattice-plugin:` delta, load a cross-origin hash-pinned `<script src>` via the
/// `lattice-plugin` scheme, and record whether it executed and whether tampered bytes were refused.
/// Runs in the REAL system WKWebView (Tauri's engine on macOS) — NOT Playwright.
fn run_plugin_selftest(app: &AppHandle) {
    use crate::plugins::scheme::e2e::{SelftestChannel, SELFTEST_CSP};
    hide_main(app);

    let url = tauri::WebviewUrl::CustomProtocol(
        "lattice-selftest://localhost/index.html".parse().expect("valid url"),
    );
    let build_err = tauri::WebviewWindowBuilder::new(app, "plugin-selftest", url)
        .visible(false)
        .build()
        .err()
        .map(|e| e.to_string());

    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        // Poll the shared channel until the webview reports back (or ~20s timeout).
        let mut waited = 0u32;
        let mut js: Option<serde_json::Value> = None;
        let (mut ok_served, mut tamper_refused, mut pm_served) = (false, false, false);
        if build_err.is_none() {
            loop {
                {
                    let ch = handle.state::<SelftestChannel>();
                    let r = ch.0.lock().unwrap();
                    ok_served = r.ok_served;
                    tamper_refused = r.tamper_refused;
                    pm_served = r.pm_served;
                    if let Some(v) = &r.js_report {
                        js = Some(v.clone());
                    }
                }
                if js.is_some() || waited >= 200 {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                waited += 1;
            }
        }

        let (spike_ran, defined, temporal, pm_ran, pm_err, mut error) = match &js {
            Some(v) => (
                v.get("spikeRan").and_then(|x| x.as_bool()).unwrap_or(false),
                v.get("defined")
                    .and_then(|x| x.as_array())
                    .map(|a| a.iter().filter_map(|s| s.as_str().map(String::from)).collect())
                    .unwrap_or_default(),
                v.get("temporal").and_then(|x| x.as_str()).unwrap_or("unknown").to_string(),
                v.get("pmRan").and_then(|x| x.as_bool()).unwrap_or(false),
                v.get("pmErr").and_then(|x| x.as_str()).map(String::from),
                v.get("factoryErr").and_then(|x| x.as_str()).map(String::from),
            ),
            None => (false, Vec::new(), "unknown".to_string(), false, None, None),
        };
        if let Some(e) = build_err {
            error = Some(format!("window build failed: {e}"));
        } else if js.is_none() {
            error = Some("timed out waiting for the webview report".to_string());
        }

        let defined: Vec<String> = defined;
        let ok_id = crate::plugins::scheme::SPIKE_OK_ID.to_string();
        let tamper_id = crate::plugins::scheme::SPIKE_TAMPER_ID.to_string();
        // Spike S1 invariant: the pinned bytes executed, the verified id was served + defined, and the
        // tampered id was refused (never defined).
        let spike_pass = spike_ran
            && ok_served
            && tamper_refused
            && defined.contains(&ok_id)
            && !defined.contains(&tamper_id);

        // W1 (05-15): when the PM fixture is configured, PM must have been served AND its module-eval
        // (its bundled Temporal fallback) must have completed in the Temporal-ABSENT engine.
        let pm_enabled = crate::plugins::scheme::e2e::pm_enabled();
        let pm_pass = !pm_enabled || (pm_served && pm_ran && temporal == "absent");

        let pass = spike_pass && pm_pass;

        let result = PluginSelftestResult {
            pass,
            spike_ran,
            defined,
            ok_served,
            tamper_refused,
            temporal,
            pm_enabled,
            pm_served,
            pm_ran,
            pm_err,
            csp: SELFTEST_CSP.to_string(),
            error,
        };
        write_out("LATTICE_SELFTEST_OUT", &result);
        handle.exit(0);
    });
}

/// `--ui-snapshot`: let the REAL main window run (real IPC, real fleet bridge), then read what it
/// rendered and exercise the herd drill-down, writing `{ board, drawer }` text to
/// `LATTICE_SELFTEST_OUT`. The page reports through `document.title` (read back via the window
/// title) so the snapshot needs no extra webview capability. Waits `LATTICE_UI_WAIT_S` (default 20)
/// before reading so the bridge's first SSH read has landed.
fn run_ui_snapshot(app: &AppHandle) {
    use std::time::Duration;
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        let wait = std::env::var("LATTICE_UI_WAIT_S").ok().and_then(|s| s.parse().ok()).unwrap_or(20u64);
        tokio::time::sleep(Duration::from_secs(wait)).await;
        let Some(w) = handle.get_webview_window("main") else {
            write_out("LATTICE_SELFTEST_OUT", &serde_json::json!({ "error": "no main window" }));
            handle.exit(1);
            return;
        };

        // Ask the page to evaluate `expr` (a JS string expression) and report it through the e2e
        // `lattice-plugin:` report channel (a script request the main CSP already allows).
        async fn grab(w: &tauri::WebviewWindow, tag: &str, expr: &str) -> Option<String> {
            use crate::plugins::scheme::e2e::SelftestChannel;
            let ch = w.app_handle().state::<SelftestChannel>();
            ch.0.lock().unwrap().js_report = None;
            let js = format!(
                "(() => {{ let v; try {{ v = String({expr}); }} catch (e) {{ v = 'ERR ' + e; }} \
                 const s = document.createElement('script'); \
                 s.src = 'lattice-plugin://localhost/__report__/r.js?n=' + Date.now() + Math.random() + '&d=' + encodeURIComponent(JSON.stringify({{ tag: {tag:?}, v }})); \
                 document.head.appendChild(s); }})()"
            );
            let _ = w.eval(&js);
            for _ in 0..50 {
                tokio::time::sleep(Duration::from_millis(100)).await;
                let r = ch.0.lock().unwrap().js_report.clone();
                if let Some(v) = r {
                    if v.get("tag").and_then(|t| t.as_str()) == Some(tag) {
                        return v.get("v").and_then(|x| x.as_str()).map(String::from);
                    }
                }
            }
            None
        }

        if let Ok(fleet) = std::env::var("LATTICE_UI_HERD") {
            // Click "Open herd in Warp" for one fleet and report the inline result message.
            let click = format!("(() => {{ const b = document.querySelector('[data-testid=open-herd-{fleet}]'); if (!b) return 'no-button'; b.click(); return 'clicked'; }})()");
            let clicked = grab(&w, "herd", &click).await;
            tokio::time::sleep(Duration::from_secs(3)).await;
            let msg = grab(&w, "herdmsg", &format!("document.querySelector('[data-testid=herd-msg-{fleet}]')?.innerText ?? 'no-msg'")).await;
            write_out("LATTICE_SELFTEST_OUT", &serde_json::json!({ "clicked": clicked, "message": msg }));
            handle.exit(0);
            return;
        }
        if std::env::var("LATTICE_UI_BRAINS").as_deref() == Ok("1") {
            // Switch to Brains, list every brain, open each one and capture its control center.
            let _ = grab(&w, "nav", "(() => { document.querySelector('[data-testid=nav-brains]').click(); return 'ok'; })()").await;
            tokio::time::sleep(Duration::from_secs(4)).await;
            let list = grab(&w, "list", "[...document.querySelectorAll('[data-testid=brain-item]')].map(b => b.innerText.replace(/\\n/g, ' | ')).join('\\n')").await;
            let n: usize = grab(&w, "n", "document.querySelectorAll('[data-testid=brain-item]').length").await.and_then(|v| v.parse().ok()).unwrap_or(0);
            let mut details = Vec::new();
            for i in 0..n {
                let _ = grab(&w, "sel", &format!("(() => {{ document.querySelectorAll('[data-testid=brain-item]')[{i}].click(); return 'ok'; }})()")).await;
                tokio::time::sleep(Duration::from_secs(6)).await;
                details.push(grab(&w, "cc", "document.querySelector('[data-testid=brain-cc]')?.innerText ?? 'no-cc'").await);
            }
            let logo = grab(&w, "logo", "document.querySelector('[data-testid=app-logo] img')?.dataset.busy ?? '?'").await;
            // Add-to-Lattice prefill (opened, read, closed — never submitted).
            let _ = grab(&w, "sel2", "(() => { const i = [...document.querySelectorAll('[data-testid=brain-item]')].find(b => b.innerText.startsWith('team-brain')); i?.click(); return 'ok'; })()").await;
            tokio::time::sleep(Duration::from_millis(800)).await;
            let _ = grab(&w, "add", "(() => { const b = document.querySelector('[data-testid=brain-add-fleet]'); if (!b) return 'no-add'; b.click(); return 'ok'; })()").await;
            tokio::time::sleep(Duration::from_millis(800)).await;
            let form = grab(&w, "form", "(() => { const d = document.querySelector('.bv-modal'); if (!d) return 'no-form'; return [...d.querySelectorAll('input, select')].map(i => (i.name || i.id || i.type) + '=' + (i.type === 'checkbox' ? i.checked : i.type === 'password' ? (i.value ? '<set>' : '<empty>') : i.value)).join(' | '); })()").await;
            let _ = grab(&w, "esc", "(() => { document.querySelector('.bv-scrim')?.click(); return 'ok'; })()").await;
            write_out("LATTICE_SELFTEST_OUT", &serde_json::json!({ "list": list, "details": details, "logoBusyAtEnd": logo, "addForm": form }));
            handle.exit(0);
            return;
        }
        if std::env::var("LATTICE_UI_LOGO").as_deref() == Ok("1") {
            // Timeline of the in-app logo (busy flag + which asset) and the Dock (frames shown so far),
            // written after every sample so a stall is visible: start → idle → Refresh → idle → open panel → idle.
            let probe = "(() => { const i = document.querySelector('[data-testid=app-logo] img'); return i ? ('busy=' + i.dataset.busy + ' ' + (i.currentSrc.includes('.webp') ? 'anim' : 'still')) : 'none'; })()";
            let t0 = std::time::Instant::now();
            let mut timeline: Vec<String> = Vec::new();
            fn push(t: &mut Vec<String>, t0: std::time::Instant, label: &str, v: Option<String>) {
                static LAST: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
                let (_, shown) = crate::dock_icon::stats();
                let moved = shown - LAST.swap(shown, std::sync::atomic::Ordering::Relaxed);
                t.push(format!("{:>5.1}s {label}: logo[{}] dock[+{moved} frames]", t0.elapsed().as_secs_f32(), v.unwrap_or_else(|| "?".into())));
                write_out("LATTICE_SELFTEST_OUT", &serde_json::json!({ "timeline": t }));
            }
            async fn until_idle(w: &tauri::WebviewWindow, probe: &str, secs: u64) -> Option<String> {
                let end = std::time::Instant::now() + Duration::from_secs(secs);
                let mut last = None;
                while std::time::Instant::now() < end {
                    last = grab(w, "p", probe).await;
                    if last.as_deref().is_some_and(|s| s.starts_with("busy=false")) {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(250)).await;
                }
                last
            }
            push(&mut timeline, t0, "at start", grab(&w, "p", probe).await);
            push(&mut timeline, t0, "after first read", until_idle(&w, probe, 40).await);
            tokio::time::sleep(Duration::from_secs(3)).await;
            push(&mut timeline, t0, "idle 3s later (dock must not move)", grab(&w, "p", probe).await);
            let _ = grab(&w, "r", "(() => { [...document.querySelectorAll('.fcc-btn')].find(b => b.innerText.includes('Refresh')).click(); return 'ok'; })()").await;
            tokio::time::sleep(Duration::from_millis(400)).await;
            push(&mut timeline, t0, "just after Refresh click", grab(&w, "p", probe).await);
            push(&mut timeline, t0, "after refresh landed", until_idle(&w, probe, 40).await);
            let _ = grab(&w, "c", "(() => { document.querySelector('.fcc-agent').click(); return 'ok'; })()").await;
            tokio::time::sleep(Duration::from_millis(300)).await;
            push(&mut timeline, t0, "just after opening agent", grab(&w, "p", probe).await);
            push(&mut timeline, t0, "after snapshot loaded", until_idle(&w, probe, 40).await);
            tokio::time::sleep(Duration::from_secs(4)).await;
            push(&mut timeline, t0, "idle 4s later (dock rested)", grab(&w, "p", probe).await);
            handle.exit(0);
            return;
        }
        if std::env::var("LATTICE_UI_ICON").as_deref() == Ok("1") {
            let (d0, s0) = crate::dock_icon::stats();
            tokio::time::sleep(Duration::from_secs(2)).await;
            let (d1, s1) = crate::dock_icon::stats();
            let logo = grab(&w, "logo", "(() => { const i = document.querySelector('[data-testid=app-logo] img'); return i ? (i.complete + ' ' + i.naturalWidth + 'x' + i.naturalHeight + ' ' + i.currentSrc.split('/').pop()) : 'no-logo'; })()").await;
            write_out("LATTICE_SELFTEST_OUT", &serde_json::json!({
                "decoded": d1, "shownBefore": s0, "shownAfter2s": s1, "advancedIn2s": s1.saturating_sub(s0),
                "decodedAtStart": d0, "logo": logo,
            }));
            handle.exit(0);
            return;
        }
        if let Ok(target) = std::env::var("LATTICE_UI_DRAWER") {
            let out = drawer_scenario(&w, &target).await;
            write_out("LATTICE_SELFTEST_OUT", &out);
            handle.exit(0);
            return;
        }
        let board = grab(&w, "board", "document.body.innerText").await;
        let clicked = grab(
            &w,
            "click",
            "(() => { const b = document.querySelector('.fcc-agent'); if (!b) return 'no-agent'; b.click(); return b.innerText; })()",
        )
        .await;
        // Wait for the drawer's herdr read to finish (it leaves the "loading…" state).
        let mut drawer = None;
        for _ in 0..30 {
            tokio::time::sleep(Duration::from_millis(500)).await;
            let d = grab(&w, "drawer", "(document.querySelector('[data-testid=agent-drawer]')?.innerText ?? 'no-drawer')").await;
            if let Some(text) = &d {
                if !text.contains("loading…") {
                    drawer = d;
                    break;
                }
            }
            drawer = d;
        }

        write_out(
            "LATTICE_SELFTEST_OUT",
            &serde_json::json!({ "board": board, "clicked": clicked, "drawer": drawer }),
        );
        handle.exit(0);
    });
}


/// `LATTICE_UI_DRAWER=<fleet>/<agent>`: in the real app, open that agent's panel, confirm the
/// Snapshot (herdr agent read) and Explain tabs show real content, mouse-drag the panel edge to the
/// 50% cap and keyboard it to the minimum, and (with `LATTICE_UI_WARP=1`) click Open in Warp.
async fn drawer_scenario(w: &tauri::WebviewWindow, target: &str) -> serde_json::Value {
    use std::time::Duration;
    async fn js(w: &tauri::WebviewWindow, tag: &str, expr: &str) -> Option<String> {
        use crate::plugins::scheme::e2e::SelftestChannel;
        let ch = w.app_handle().state::<SelftestChannel>();
        ch.0.lock().unwrap().js_report = None;
        let code = format!(
            "(() => {{ let v; try {{ v = String({expr}); }} catch (e) {{ v = 'ERR ' + e; }} \
             const s = document.createElement('script'); \
             s.src = 'lattice-plugin://localhost/__report__/r.js?n=' + Date.now() + Math.random() + '&d=' + encodeURIComponent(JSON.stringify({{ tag: {tag:?}, v }})); \
             document.head.appendChild(s); }})()"
        );
        let _ = w.eval(&code);
        for _ in 0..50 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            let r = ch.0.lock().unwrap().js_report.clone();
            if let Some(v) = r {
                if v.get("tag").and_then(|t| t.as_str()) == Some(tag) {
                    return v.get("v").and_then(|x| x.as_str()).map(String::from);
                }
            }
        }
        None
    }
    async fn body_when_loaded(w: &tauri::WebviewWindow, tag: &str) -> Option<String> {
        for _ in 0..40 {
            tokio::time::sleep(Duration::from_millis(500)).await;
            let b = js(w, tag, "document.querySelector('[data-testid=drill-body]')?.innerText ?? 'no-body'").await;
            if let Some(t) = &b {
                if t != "loading…" && t != "(empty)" {
                    return b;
                }
            }
        }
        None
    }
    let (fleet, agent) = target.split_once('/').unwrap_or(("", ""));
    let click = format!(
        "(() => {{ const row = document.querySelector('[aria-label=\"Fleet {fleet}\"]'); if (!row) return 'no-row'; \
           const b = [...row.querySelectorAll('.fcc-agent')].find(x => (x.getAttribute('title')||'').startsWith('{agent} ')); \
           if (!b) return 'no-agent'; b.click(); return 'clicked'; }})()"
    );
    let clicked = js(w, "click", &click).await;
    let tabs = js(w, "tabs", "[...document.querySelectorAll('[data-testid=agent-drawer] .fcc-tab')].map(t => t.innerText).join('|')").await;
    let snapshot = body_when_loaded(w, "snap").await;
    let _ = js(w, "explain", "(() => { const t = [...document.querySelectorAll('.fcc-tab')].find(x => x.innerText === 'Explain'); t.click(); return 'ok'; })()").await;
    let explain = body_when_loaded(w, "expl").await;
    let width = "document.querySelector('[data-testid=agent-drawer]').offsetWidth + '/' + window.innerWidth";
    let w0 = js(w, "w0", width).await;
    let _ = js(w, "drag", "(() => { const h = document.querySelector('[data-testid=drawer-resize]'); const r = h.getBoundingClientRect(); \
        const ev = (t, x) => h.dispatchEvent(new PointerEvent(t, { pointerId: 7, clientX: x, clientY: r.top + 50, bubbles: true })); \
        ev('pointerdown', r.left + 3); ev('pointermove', 400); ev('pointermove', 20); ev('pointerup', 20); return 'ok'; })()").await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let w_dragged = js(w, "w1", width).await;
    let _ = js(w, "keys", "(() => { const h = document.querySelector('[data-testid=drawer-resize]'); h.focus(); for (let i = 0; i < 100; i++) h.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true })); return 'ok'; })()").await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let w_min = js(w, "w2", width).await;
    let mut warp = serde_json::Value::Null;
    if std::env::var("LATTICE_UI_WARP").as_deref() == Ok("1") {
        let _ = js(w, "warp", "(() => { document.querySelector('[data-testid=open-in-warp]').click(); return 'ok'; })()").await;
        tokio::time::sleep(Duration::from_millis(2500)).await;
        let msg = js(w, "warpmsg", "document.querySelector('.fcc-warp-msg')?.innerText ?? 'no-msg'").await;
        let stem = format!("lattice_{}_{}", fleet.replace('-', "_"), agent.replace('-', "_"));
        let path = std::path::Path::new(&std::env::var("HOME").unwrap_or_default()).join(".warp/tab_configs").join(format!("{stem}.toml"));
        warp = serde_json::json!({ "message": msg, "config": std::fs::read_to_string(&path).ok() });
    }
    let _ = js(w, "close", "(() => { const b = document.querySelector('[data-testid=agent-drawer] [aria-label=Close]'); if (!b) return 'no-close'; b.click(); return 'clicked'; })()").await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let closed = js(w, "closed", "document.querySelector('[data-testid=agent-drawer]') ? 'still-open' : 'closed'").await;
    serde_json::json!({
        "clicked": clicked, "tabs": tabs, "snapshot": snapshot, "explain": explain,
        "width0": w0, "widthDragged": w_dragged, "widthMin": w_min, "warp": warp, "closed": closed,
    })
}

fn hide_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.hide();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn result_json_shape() {
        let r = SelftestResult { outcome: UpdateOutcome::NoUpdate, from_version: "0.1.0".into(), to_version: None, error: None };
        let v = serde_json::to_value(&r).unwrap();
        assert_eq!(v["outcome"], "no-update");
        assert_eq!(v["fromVersion"], "0.1.0");
    }
}
