// S1 engine probe (Phase 5, plan 05-01 Task 1; D-02).
//
// Proves, in the REAL system WKWebView (the exact engine Tauri uses on macOS), whether a
// `<script src="lattice-plugin://...">` served by a custom URL-scheme handler EXECUTES under a CSP
// of `script-src 'self' lattice-plugin:` with NO 'unsafe-eval' — the only CSP-safe loader mechanism
// (05-RESEARCH.md "Pattern 1: CJS wrapper, no eval"; Pitfall 1). Also records whether
// `globalThis.Temporal` is present (it is ABSENT in the system WKWebView; Playwright's bundled
// WebKit HAS it, so Playwright cannot be trusted for this — 05-RESEARCH.md, A9).
//
// Output: exactly one JSON line to stdout: {temporal, customSchemeScriptRan, inlineScriptBlocked, csp}.
// All diagnostics go to stderr. The process exits 0 once the probe has produced a result.

import Cocoa
import WebKit
import Foundation

// CSP mirrors the shipping Lattice CSP (src-tauri/tauri.conf.json) with the S1 delta applied to
// script-src: `'self' lattice-plugin:`. No 'unsafe-eval', no remote hosts.
let CSP = "default-src 'self'; script-src 'self' lattice-plugin:; style-src 'self' 'unsafe-inline'; img-src 'self' data: asset:; font-src 'self'; connect-src ipc: http://ipc.localhost; object-src 'none'"

// Host document is served from the `app` scheme (this is `'self'`). The plugin script is served from
// the DISTINCT `lattice-plugin` scheme, so it is cross-origin and can only run because of the
// `lattice-plugin:` delta — exactly the real scenario. An inline <script> is a negative control: the
// shipping CSP has no 'unsafe-inline', so it MUST be blocked, proving the policy is actually enforced.
let HOST_HTML = """
<!doctype html><html><head>
<meta http-equiv="Content-Security-Policy" content="\(CSP)">
</head><body>
<script>window.__inline_ran = 1;</script>
<script src="lattice-plugin://localhost/probe/main.js"></script>
</body></html>
"""

// The "plugin" bytes, served via the custom scheme. If CSP lets this run, __probe_ok becomes 1.
let PLUGIN_JS = "window.__probe_ok = 1;"

final class SchemeHandler: NSObject, WKURLSchemeHandler {
    func webView(_ webView: WKWebView, start task: WKURLSchemeTask) {
        guard let url = task.request.url else { task.didFailWithError(URLError(.badURL)); return }
        let body: Data
        let mime: String
        if url.scheme == "lattice-plugin" {
            body = PLUGIN_JS.data(using: .utf8)!
            mime = "application/javascript"
        } else {
            body = HOST_HTML.data(using: .utf8)!
            mime = "text/html"
        }
        let resp = HTTPURLResponse(
            url: url, statusCode: 200, httpVersion: "HTTP/1.1",
            headerFields: ["Content-Type": "\(mime); charset=utf-8", "Content-Length": "\(body.count)"]
        )!
        task.didReceive(resp)
        task.didReceive(body)
        task.didFinish()
    }
    func webView(_ webView: WKWebView, stop task: WKURLSchemeTask) {}
}

func emit(temporal: String, ran: Bool, inlineBlocked: Bool) {
    let obj: [String: Any] = [
        "temporal": temporal,
        "customSchemeScriptRan": ran,
        "inlineScriptBlocked": inlineBlocked,
        "csp": CSP,
    ]
    let data = try! JSONSerialization.data(withJSONObject: obj, options: [.sortedKeys])
    FileHandle.standardOutput.write(data)
    FileHandle.standardOutput.write(Data("\n".utf8))
}

final class Driver: NSObject, WKNavigationDelegate {
    let webView: WKWebView
    let handler = SchemeHandler()
    var polls = 0

    override init() {
        let config = WKWebViewConfiguration()
        // Both schemes MUST be registered before the webview is created.
        config.setURLSchemeHandler(handler, forURLScheme: "app")
        config.setURLSchemeHandler(handler, forURLScheme: "lattice-plugin")
        webView = WKWebView(frame: NSRect(x: 0, y: 0, width: 400, height: 300), configuration: config)
        super.init()
        webView.navigationDelegate = self
    }

    func load() {
        webView.load(URLRequest(url: URL(string: "app://localhost/index.html")!))
    }

    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        poll()
    }

    func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
        FileHandle.standardError.write(Data("navigation didFail: \(error)\n".utf8))
    }

    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
        FileHandle.standardError.write(Data("navigation didFailProvisional: \(error)\n".utf8))
    }

    func poll() {
        let js = "JSON.stringify({t: typeof globalThis.Temporal, ran: window.__probe_ok === 1, inline: window.__inline_ran === 1})"
        webView.evaluateJavaScript(js) { [weak self] result, _ in
            guard let self = self else { return }
            var temporal = "unknown"
            var ran = false
            var inlineRan = false
            if let s = result as? String,
               let d = s.data(using: .utf8),
               let o = try? JSONSerialization.jsonObject(with: d) as? [String: Any] {
                if let t = o["t"] as? String { temporal = (t == "undefined") ? "absent" : "present" }
                ran = (o["ran"] as? Bool) ?? false
                inlineRan = (o["inline"] as? Bool) ?? false
            }
            self.polls += 1
            // The custom-scheme script loads asynchronously; give it up to ~3s to execute.
            if ran || self.polls >= 30 {
                emit(temporal: temporal, ran: ran, inlineBlocked: !inlineRan)
                exit(0)
            } else {
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.1) { self.poll() }
            }
        }
    }
}

let app = NSApplication.shared
app.setActivationPolicy(.prohibited)
let driver = Driver()
// Hard safety timeout: if the webview never loads at all, still exit (non-zero via no stdout line).
DispatchQueue.main.asyncAfter(deadline: .now() + 15) {
    FileHandle.standardError.write(Data("probe hard timeout\n".utf8))
    exit(2)
}
DispatchQueue.main.async { driver.load() }
app.run()
