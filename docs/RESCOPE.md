# Rescope — Lattice is a Brain Command Center *beside* Obsidian (2026-11)

**Decision (owner, 2026-11):** The purpose of this app is **personal use, not a product to sell.** So we
stop *reimplementing* Obsidian and instead **use Obsidian itself** as the editor + visual layer (real
vault, real community plugins, graph/canvas/Bases, sync), and build the unique value — the **brain command
center + multi-brain switcher + system/jobs awareness** — as a **small standalone Tauri companion window**
that runs *beside* Obsidian.

Architecture chosen: **Small Tauri companion** (not an Obsidian plugin, not a plugin+sidecar). It keeps the
full Rust core (keychain, MCP, filesystem, isolation) in its own window and reuses the most existing code.

## What Lattice IS now

A personal command-center window, macOS-first, that:
- **Runs and switches between N "brains"** (gbrain / any MCP brain server): add/remove/connect, switch the
  active brain, search / recall / remember, pages/skills, offline queue — with **per-brain isolation** and
  **keychain-only scoped tokens** (one brain's token/scope never reaches another; reads may fan out, writes
  target exactly one brain).
- **Is aware of the system** — read-only dashboards over the agent workspace in the vault: the PM board
  (`_System/pm`, obsidian-pm schema), nightly **jobs/runs** (`_System/Runs`, `_System/Jobs`), **reviews**,
  and the OKF linter. "A control center aware of the jobs, the system, and the work used by the board."
- **Opens notes in Obsidian** (`obsidian://open?vault=<v>&file=<path>`) — Lattice does **not** edit notes;
  Obsidian is the editor.
- Reads the vault **on disk** (read-only for dashboards); writes, when any, go only to the brain (remember)
  or are explicit owner actions.

## Reuse vs shelve

**REUSE (built + green this project):**
- **Phase 0** — the Tauri app shell, updater, privilege boundary (commands-down/events-up), `selftest`.
- **Phase 4** — the generic **N-brain MCP client** (`brain-client`): isolation suite, OAuth 2.1, offline
  outbox, SSRF/DNS-pin `netpolicy`, `secrets`/keychain, the brains UI (connectors/search/recall/remember/
  queue). **This is the crown jewel and is reused ~verbatim.**
- **Phase 6** — the agent dashboards (PM `BoardView`, `JobsView`, OKF linter in TS, the control-center
  surface) + the read-only audit. Reused as the companion's primary content.
- Supporting Rust: `vault-fs` (read side), `redact`, `vault-index`/`vault-search` (optional, for finding
  notes to open in Obsidian).

**SHELVE (committed in git for reference; NOT part of the companion):**
- **Phase 1** standalone CM6 editor as the primary surface (Obsidian is the editor). A minimal read-only
  preview may survive for convenience, but notes open in Obsidian.
- **Phase 5** plugin-compat shim (Obsidian runs real plugins natively — no shim needed).
- **Phase 3** sync + auth + crypto (Obsidian Sync / the owner's own git handles sync; no custom backend).
- **Phase 2** native signature views (Obsidian renders graph/canvas/Bases).
- **Phase 0** product-grade signing/notarization as a *release* concern (a personal unsigned/ad-hoc build
  is fine; keep the updater only if convenient).

The shelved code stays on `main` (it is all committed + green); it is simply not wired into the companion's
primary surface. Nothing is deleted.

## Why this is the right call for a personal tool

The standalone rebuild was justified only by a **product** framing: "ship something that is Obsidian-grade
without shipping modified Obsidian," plus "no compromise vs Obsidian" and "run real plugins." For personal
use all three are best satisfied by **running actual Obsidian** (free for personal use; plugins are MIT;
the brain is the owner's). The defensible, unique value was never the Obsidian clone — it is the
**multi-brain command center + system awareness**, which is a focused build and already mostly exists
(Phases 4 + 6). This pivot keeps that value and drops the clone scaffolding.

## Build direction (companion)

1. **Primary surface = the command center.** The companion window boots to brains + board/jobs/system — not
   an editor. (Repurpose the app shell / routing; the Phase-6 control-center + Phase-4 brain panel become the
   main views, not a modal/secondary panel.)
2. **Vault path config** — point at the owner's Obsidian vault (configurable; nothing hardcoded).
3. **Open-in-Obsidian** — every note reference (board tickets, search hits, jobs) opens via `obsidian://`.
4. **Brain switcher** prominent in the chrome; multi-brain management first-class.
5. Keep the hardened Rust posture (keychain-only tokens, isolation, redaction, SSRF) from Phase 4.

Validation anchor shifts accordingly: the companion connects a brain and answers a recall; the dashboards
render the real `_System/` board + jobs read-only; a note opens in Obsidian. Byte-stable-editor / sync /
plugin-shim gates are retired for the companion (they belong to the shelved standalone).
