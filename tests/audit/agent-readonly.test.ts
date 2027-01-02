// @vitest-environment node
// Static audit: src/agent is READ-ONLY and unprivileged. No write APIs, no HTML sinks, no eval,
// no dynamic import; the Rust command surface (commands.list) must not grow in this phase.
import { describe, it, expect } from "vitest";
import fs from "node:fs";
import path from "node:path";
import { createHash } from "node:crypto";

const root = path.resolve(__dirname, "../..");

const FORBIDDEN: [string, RegExp][] = [
  ["Vault.modify", /\.\s*modify\s*\(/],
  ["Vault.create", /\.\s*create\s*\(/],
  ["Vault.createFolder", /\.\s*createFolder\s*\(/],
  ["Vault.rename", /\.\s*rename\s*\(/],
  ["Vault.trash", /\.\s*trash\s*\(/],
  ["Vault.delete", /\.\s*delete\s*\(/],
  ["Vault.rawWrite", /\brawWrite\b/],
  ["vault_write", /\bvault_write\b/],
  ["ipc write fn", /\b(writeNote|createNote|createFolder|renameEntry|trashEntry|deleteSecret)\b/],
  ["{@html}", /\{@html\b/],
  ["innerHTML", /\binnerHTML\b/],
  ["outerHTML", /\bouterHTML\b/],
  ["eval", /\beval\s*\(/],
  ["new Function", /\bnew\s+Function\b/],
  ["dynamic import", /\bimport\s*\(/],
];

function stripComments(text: string): string {
  return text
    .replace(/\/\*[\s\S]*?\*\//g, " ")
    .replace(/<!--[\s\S]*?-->/g, " ")
    .replace(/(^|[^:"'`\\])\/\/[^\n]*/g, "$1");
}

export function scanSource(text: string): string[] {
  const src = stripComments(text);
  return FORBIDDEN.filter(([, re]) => re.test(src)).map(([name]) => name);
}

function walk(dir: string, out: string[]): void {
  for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
    const p = path.join(dir, e.name);
    if (e.isDirectory()) {
      if (e.name === "testing") continue;
      walk(p, out);
    } else if (e.isFile() && /\.(ts|svelte)$/.test(e.name) && !e.name.endsWith(".test.ts")) out.push(p);
  }
}

// sha256 of src-tauri/commands.list. Re-pinned in plan 03-18 after Phase 3's register-once
// sync_*/auth_* surface landed (plan 03-04, D-03 — phases built out of order; the previous baseline
// predated the 21 sync/auth commands). The authorized growth is exactly those 21 commands; the audit
// cross-checks confirm it is non-secret-shaped and drift-free (audit-sync-boundary S1/S5/S6:
// commands.list == isolation ALLOWED == capabilities, no token/secret/password/passphrase names).
// Composition at that pin: 25 brain_ + 10 plugin_ + 21 sync_/auth_ + core vault/agent = 84 lines.
// Re-pinned for the Fleet Control Center (docs/RESCOPE.md): +5 read-only fleet bridge commands —
// fleet_cached, fleet_refresh_now, fleet_host_set, herd_agent_view, herd_agent_explain — plus
// herd_open_in_warp (writes a Warp Tab Config + opens warp://). All name-validated, none
// secret-shaped, registered in all three ACL places (= 90 lines).
// Re-pinned for the brain read surface: +2 read-only brain commands — brain_read (calls one tool
// from a fixed Rust allowlist of non-writing tools, args size/depth-checked before any network) and
// brain_public_info (unauthenticated GET of /health + oauth-protected-resource metadata, never
// sends a credential). Both take brain_id first, none secret-shaped, registered in all three ACL
// places (27 brain_ commands; = 92 lines).
// + fleet_open_in_warp (whole herd as one Warp tab; writes ~/.lattice/herd scripts + a Warp Tab
// Config, opens warp://). Name-validated, no secrets (= 93 lines).
// Re-pinned for blocked-agent alert settings (LCC-04): +3 commands, each registered in all three ACL places
// (+ dist-isolation) and none secret-shaped (no getter, no "token" in a name; the access credential goes through the
// existing write-only secret_set / secret_delete under keychain kind "ntfy"):
//   fleet_alerts_config_get — reads the saved alert config (a secret-free KV key) plus two facts about the credential
//     (its keychain id and a boolean "set"); never a value. Read-only.
//   fleet_alerts_config_set — validates (fleet-alerts rules + the brains' address policy), saves the secret-free
//     config and restarts the in-process ntfy sender. No remote command, nothing a fleet can see.
//   fleet_alerts_test — sends one clearly-labelled test message to the saved ntfy server with the stored credential
//     (read in Rust); returns only ok/failed and a short reason (= 96 lines).
// Re-pinned for the notification channels (LCC-17): the three fleet_alerts_* commands are replaced by six, each registered
// in all three ACL places (+ dist-isolation), none secret-shaped (the credential still goes through secret_set / secret_delete
// under keychain kind "ntfy"; only a boolean "set" comes back):
//   notifications_get — reads the saved channel registry (a secret-free KV key; migrates the old single-topic key) plus the
//     credential's keychain id and a boolean "set". Read-only apart from that one-time migration write.
//   notifications_server_set — validates (registry rules + the brains' address policy), saves, restarts the in-process sender.
//   notifications_channel_set — validates one channel's enabled flag and topic, saves, restarts the sender.
//   notifications_test — one clearly-labelled test message to one channel (credential read in Rust); only ok/failed + a reason.
//   notifier_status — Mac only: config path, whether config.yml / config.yml.bak / /Applications/ntfy-macos.app exist, whether
//     an ntfy-macos process runs, and whether the ntfy-macos keychain holds a token for the saved server (a boolean from the
//     exit status of `security find-generic-password` with no -w or -g; the token is never read). Read-only.
//   notifier_config_write — Mac only: writes ~/.config/ntfy-macos/config.yml generated from the saved registry (no token, no
//     actions, no scripts), keeping one .bak. The only file-writing command of the six; takes no path argument (= 99 lines).
// Re-pinned for the Simulate blocked agent check (LCC-23): +1 command, each registered in all three places (+ dist-isolation)
// and none secret-shaped (no token in a name, no credential in the answer):
//   notifications_simulate_blocked — sends a real blocked alert (attention) and then a real cleared alert (status) for a
//     simulated agent, through the same notify() as a real alert, with the saved server and the stored credentials; returns
//     one outcome per step (sent, or not sent and why). Takes no input (= 100 lines).
// Re-pinned for the event collector (LCC-19), merged with LCC-23: +1 read-only command, registered in all three ACL places
// (+ dist-isolation), not secret-shaped:
//   events_week — returns the text of one weekly event-log file (<app_data_dir>/events/events-<week>.jsonl) or null when it is
//     missing or over the 8 MiB read cap. Takes only a week name, validated as YYYY-Www in Rust before any file is opened, so
//     the webview never names a path. The log holds enums and validated names only (no text, titles, paths or secrets;
//     docs/design/event-history.md section 6). Read-only.
// The pin is over the merged list with both commands, notifications_simulate_blocked and events_week (= 101 lines).
// Re-pinned for the Brains dashboard (LCC-30, option A1): +8 commands, each registered in all three ACL places (+ dist-isolation),
// none token-shaped (no "token" in a name; the password goes in and never comes out):
//   dashboard_status — whether the brain has a control-center URL, whether a password is saved (a boolean) and whether a login session
//     is held in memory; never a value. Read-only.
//   dashboard_url_set — sets or (empty) removes the brain's control-center URL: https, an origin only, validated with the brains'
//     address policy; stored in a private file (dashboard-cc.json), not a secret.
//   dashboard_password_set — WRITE-ONLY: the owner password goes to the OS keychain (kind ccpass, account = the brain id) and is never
//     returned or echoed; registered for log redaction first. There is no getter.
//   dashboard_password_clear — removes it from the keychain and ends the in-memory session.
//   dashboard_get — the cached dashboard (every section with its last good value and age). No network. Read-only.
//   dashboard_refresh — logs in if needed (POST /api/login, the only non-GET request there is) and GETs overview, health history and
//     usage 7/28/90 into the cache; the 12 h cookie stays in Rust memory; a failure is a fixed [dashboard/<code>] reason.
//   dashboard_history — a cached series over 7, 28 or 90 days. No network. Read-only.
//   dashboard_list — one 50-row page of pages, links, timeline, tags, facts or fact_entities (GET, not cached).
// The pin is over the list with those 8 (= 109 lines).
// Re-pinned for local herd creation & lifecycle controls from a user-configured fleet repo: +4 commands, each registered in
// all three ACL places (+ dist-isolation), none secret-shaped:
//   local_herd_config_get — reads the configured fleet repo checkout state, Teams/team.roles, and non-secret defaults.
//   local_herd_config_sync — clones the configured fleet repo if missing or fast-forward pulls when clean.
//   local_herd_create — validates inputs and runs provision-local.sh (and optional start/team-up) for a new local herd.
//   local_herd_action — runs start | stop | team_up | team_down on a managed local herd under ~/.config/herd/herds/.
// The pin is over the list with those 4 (= 113 lines).
// Re-pinned for read-only Herd Inbox viewer: +1 command, registered in all three ACL places (+ dist-isolation), non-secret:
//   local_herd_inbox_read — strictly read-only snapshot of ~/.local/share/herd/inbox (log.jsonl, boxes, tick.log).
// The pin is over the list with that 1 (= 114 lines).
// Re-pinned for per-herd brain switching: +1 command, registered in all three ACL places (+ dist-isolation), non-secret:
//   local_herd_brain_set — updates BRAIN_NAME / BRAIN_URL / BRAIN_REQUIRED for a local herd (local or remote brain).
// Re-pinned for local-first standalone release: replaced SSH-only fleet_host_set with local_herd_config_set
// (validates and persists the user's fleet-config git repo URL and under-$HOME checkout path; = 115 lines).
// Re-pinned for multi-inbox switching: +1 command, registered in all three ACL places (+ dist-isolation), non-secret:
//   local_herd_inbox_set — switches a local herd's inbox (`shared`, per-herd `<herd>/state/inbox`, or named; = 116 lines).
// Re-pinned for embedded agent terminals (portable-pty + ghostty-web): +4 commands, registered in all three ACL places
// (+ dist-isolation), none secret-shaped. Only validated local `HERDR_SESSION=... herdr agent attach <agent>` sessions
// may be opened (no shell execution, no arbitrary command string from the webview; = 120 lines):
//   herd_terminal_open — spawns a PTY attached to a validated local fleet/agent; returns opaque session id.
//   herd_terminal_write — writes user keystrokes to an existing PTY session by id.
//   herd_terminal_resize — resizes an existing PTY session (clamped bounds).
//   herd_terminal_close — kills and removes an existing PTY session.
const COMMANDS_LIST_SHA256 = "4ae1fbe9338f7c4c613a8ba8e8f51357c55bf3e703d7ec6918e8f9d98319e549";

describe("agent read-only audit", () => {
  it("src/agent contains no write APIs or HTML/eval/dynamic-import sinks", () => {
    const files: string[] = [];
    walk(path.join(root, "src/agent"), files);
    const violations: string[] = [];
    for (const f of files) {
      for (const v of scanSource(fs.readFileSync(f, "utf8"))) violations.push(`${f.slice(root.length + 1)}: ${v}`);
    }
    expect(violations).toEqual([]);
  });

  it("commands.list is unchanged (no ACL growth)", () => {
    const text = fs.readFileSync(path.join(root, "src-tauri/commands.list"), "utf8");
    expect(createHash("sha256").update(text).digest("hex")).toBe(COMMANDS_LIST_SHA256);
  });

  it("scanner is not vacuous", () => {
    expect(scanSource("vault.modify(f, x)")).toContain("Vault.modify");
    expect(scanSource("<div>{@html x}</div>")).toContain("{@html}");
    expect(scanSource("el.innerHTML = x")).toContain("innerHTML");
    expect(scanSource("await import('./x')")).toContain("dynamic import");
    expect(scanSource("// vault.modify(f)\nconst a = 1;")).toEqual([]);
  });
});
