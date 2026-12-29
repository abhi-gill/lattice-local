# Event history (LCC-05 design)

Status: **option (a) decided** (Abhi, 2026-11-15, Decision on issue #6: the collector runs inside Lattice on the Mac; the week is
Monday 00:00 America/Chicago; a VPS daemon is revisited with LCC-10). **Built in LCC-19** (`src-tauri/crates/event-log`, glue in
`src-tauri/src/collector.rs`, `events_week`, the Fleets coverage line); see `docs/tickets/LCC-19.md`, which also lists what LCC-19 writes
(the collector and bridge-diff kinds) and what waits on section 11's open facts (ticket, release and deploy kinds). Agent-to-agent message
events are not observable read-only through Herdr 0.9.5 (LCC-19 ticket doc). Workstream 3 of the Lattice control-center brief.
Scope of this doc: the log format, the sources, the reader contract LCC-06 builds against, and the two collector options.

## 1. Why

The fleet bridge (`src-tauri/src/commands/fleet.rs`) keeps one live `FleetState` snapshot, refreshed every 10 s and replaced each
time. Nothing remembers what changed. The Clients view and the weekly per-client summary need counts over time: how long a fleet
was down, which agents were blocked and for how long, which tickets moved, and which releases shipped. Those come from an
append-only event log.

The log lives outside the vault, in Lattice's own app data (option a) or in a collector's own state directory (option b). Lattice
stays read-only on the vault (`docs/RESCOPE.md`).

## 2. What is recorded

| kind | when | fields beyond the envelope | source |
|---|---|---|---|
| `collector.start` | a collector run begins | `collector`, `app`, `every` (heartbeat seconds) | collector |
| `collector.heartbeat` | every `every` seconds while running | `collector` | collector |
| `collector.stop` | clean stop | `collector`, `reason`: `quit` \| `disabled` | collector |
| `collector.capped` | the current file reached its size cap (5.4) | `collector` | collector |
| `bridge.read` | the bridge's read result changes (ok to failing, or back) | `ok`, `error?`: `ssh-unreachable` \| `ssh-auth` \| `remote-failed` \| `parse` | bridge diff |
| `fleet.service` | a fleet's Herdr server goes up or down | `active` | bridge diff (`serviceActive`) |
| `agent.state` | an agent's status changes, appears or disappears | `agent`, `from`, `to` (status or `null` = not in the roster) | bridge diff (`agents[].status`) |
| `brain.reachable` | the fleet's brain reachability changes | `brain`, `reachable` | bridge diff (`brain.reachable`) |
| `brain.mcp` | `claude mcp list` connected changes | `brain`, `connected` | bridge slow probe (`brain.mcpConnected`) |
| `ticket.status` | a ticket's `status` changes on a client's board | `board`, `ticket`, `from`, `to` (status or `null` = created or removed) | board git history, or board diff (7.2) |
| `release.published` | a release appears on the client's repo | `repo`, `tag`, `prerelease` | GitHub Releases (7.3) |
| `deploy.status` | a staging or production deployment finishes | `repo`, `env`: `staging` \| `production`, `tag`, `state`: `success` \| `failure` \| `error` \| `inactive` | GitHub Deployments (7.3), optional |

Agent statuses are the bridge's own: `idle | working | blocked | done | unknown`. Ticket statuses are the board's, lowercased
(`todo | in-progress | blocked | review | done | cancelled`). Any other status is recorded as `other`.

Kinds are only ever added; a meaning never changes within `v: 1`. Readers skip kinds they do not know and count them (section 9).
That leaves room for the cost workstream (LCC-07/08) to add a `cost.*` kind later without a version bump.

## 3. Format

JSONL in UTF-8: one JSON object per line, each line ending in `\n`, no blank lines, no pretty printing.

### 3.1 Envelope (every line)

| field | type | rule |
|---|---|---|
| `v` | `1` | schema version. A reader handles `v: 1` and skips (and counts) any other value. |
| `id` | string | unique per event; see 4.1. ≤ 200 chars. |
| `ts` | string | when the change happened, or for polled kinds when it was first observed. ISO 8601 UTC with milliseconds and `Z`, as from `Date.prototype.toISOString`. |
| `kind` | string | one of section 2, `[a-z]+(\.[a-z]+)+`. |
| `src` | string | `mac` \| `vps` (a collector's own observation), `git` \| `board` (ticket sources), `github` (releases, deploys). |
| `fleet` | string \| null | fleet name (`valid_name`). `null` only for `collector.*` and `bridge.read`. Set on ticket, release and deploy events when the registry maps the board or repo to a fleet; otherwise `null`. |
| `client` | string? | the registry slug the collector resolved when it wrote the line. A hint for humans and grep; readers join on `fleet`, `repo` or `board` instead (9.3), so a renamed client keeps its history. |
| `base` | `true`? | a baseline, not a change: the state as known when a run or a file starts (4.3). |

### 3.2 Field rules

Every string a collector writes is either an enum from section 2 or matches a fixed pattern, and the writer refuses anything
else. The reader checks again and drops the line, counting it as `malformed`.

- `fleet`, `agent`, `client`, `brain`: `valid_name` from `fleet.rs` (`[a-z0-9_-]`, 1 to 64).
- `repo`: `owner/name`, each part `[A-Za-z0-9_.-]{1,100}`.
- `tag`: `[A-Za-z0-9_.+-]{1,64}`. `ticket`: the task's frontmatter `id`, `[A-Za-z0-9_.-]{1,64}`.
- `board`: the registry's vault-relative board folder: POSIX, no leading `/`, no `..` segment, ≤ 200 chars.
- `collector`: `m<epoch ms>` or `v<epoch ms>` (4.1). `app`: the app version, `[0-9A-Za-z.+-]{1,32}`.
- No free text anywhere: no messages, titles, descriptions or error strings. Errors are the enum in section 2.

A line is at most 1024 bytes (the longest in the fixture is 257). The writer drops a longer line and does not write it.

### 3.3 Example line

```json
{"v":1,"id":"m1793664000000-8","ts":"2026-11-03T02:10:00.000Z","kind":"agent.state","src":"mac","fleet":"acme","client":"acme","agent":"junior-dev-1","from":"working","to":"blocked"}
```

## 4. Ids, ordering and dedupe

### 4.1 Ids

- **Collector observations** (`mac`/`vps`): `<collector>-<seq>`. `collector` is `m` (Mac) or `v` (VPS) plus the run's start time in
  epoch ms, and `seq` counts from 0 within the run. The id is unique as long as one host does not start two runs in the same
  millisecond, which the single-writer lock (5.4) rules out. There is no randomness, so nothing in the log looks like a secret
  to a scanner.
- **Events with a natural key** use it, so a re-scan or a second collector writes the same id:
  - `git:<commit sha>:<board>:<ticket>`
  - `board:<collector>-<seq>` (a board diff has no natural key; see 7.2)
  - `gh:release:<repo>:<tag>`
  - `gh:deploy:<repo>:<deployment status id>`

### 4.2 Ordering

- File order is append order. It is not `ts` order: git backfill (7.2) appends events whose `ts` is in the past.
- Readers sort by `(ts, file order)`, a stable sort. Events with the same `ts` keep their file order, so a run's baseline lines
  stay in their written order after its `collector.start`.
- `ts` comes from the collector host's clock. A clock step backwards can put a later event before an earlier one; readers do
  not try to repair this.

### 4.3 Baselines

When a run starts, and when it opens a new file (5.2), the collector first writes the full state it knows, with `base: true`:
- when it opens a new file mid-run: a `collector.start` for the running run (same `collector`, same `every`, `ts` = now,
  `base: true`), so the file's heartbeats have a period without the file where the run really started. (At a real start, the
  run's own `collector.start` comes first, without `base`.)
- `fleet.service`, `brain.reachable` and `brain.mcp` for every fleet;
- `agent.state` for every agent, with `from: null`;
- the latest `release.published` for every registered repo, keeping that release's own `ts`.

Each file is therefore self-contained for state questions. The reader never needs a file older than the window it summarizes.

A baseline that differs from the last state before a gap is a change that happened during the gap. The reader counts it as a
change (for example "went down") but cannot say exactly when; see 9.4.

### 4.4 Dedupe

- **Exact duplicates:** the reader keeps the first line with a given `id` and drops later ones, counted as `duplicate`.
- **State repeats:** an `agent.state`, `fleet.service` or `brain.*` line whose state equals the key's current state is not a
  transition. Baselines often repeat; they confirm a state, and the reader uses them for coverage only.
- **One ticket source per board.** A board uses either git history or a board diff (7.2), never both, so one move is not
  counted twice. `src` says which was used.

## 5. Files

### 5.1 Location

- Option (a): `<app_data_dir>/events/`, which on macOS is `~/Library/Application Support/app.lattice.desktop/events/`. This sits
  next to `bookmarks/`, which already uses `app_data_dir` (`src-tauri/src/lib.rs`).
- Option (b): the daemon's own state directory, mirrored to the same local directory (8.2).

### 5.2 Rotation

There is one file per ISO week in UTC: `events-2026-W45.jsonl`.
- An event goes into the file for the week that contains its `ts`. A git backfill line from last week is appended to last week's
  file, as long as that file is still within retention.
- Baselines go into the file they open, whatever their `ts`.
- Why weekly: the summary reads at most two files. The owner's week (Monday 00:00 America/Chicago) overlaps two UTC ISO weeks.
  A file is about 2.5 MiB (5.3), the same order as the jobs dashboard's 2 MiB read cap.

### 5.3 Size

A typical line is 180 to 260 bytes. Estimate:
- Agent changes dominate: 30 agents × about 50 changes a day × 190 B ≈ 285 KiB a day, about 2 MiB a week.
- Heartbeats: every 300 s × 110 B ≈ 220 KiB a week.
- Everything else is small.

### 5.4 Caps and the single writer

- **Line cap:** 1024 bytes (3.2).
- **File cap: 8 MiB.** When the current week's file reaches it, the collector writes one `collector.capped` line and stops
  appending collector observations until the next week starts. The git and GitHub pollers pause without moving their cursors,
  so they backfill later. The reader shows the rest of the week as a gap with reason `capped`.
- **Read cap:** the read command returns at most 8 MiB per file (8.1). A larger file comes back as "too large", the way
  `jobsSource` handles an over-cap file.
- **Single writer:** at start, the collector takes an exclusive lock on `events/.lock` with `std::fs::File::try_lock`
  (stable since Rust 1.89; the toolchain is 1.90) and holds it for the run. A second instance does not collect and says so.
- **Writes:** each line is one `write` call on a file opened for append, then flushed. A crash can leave one torn last line
  with no `\n`. The reader ignores a final line that has no `\n` (it may still be being written) and counts any other
  unparsable line as `malformed`.

### 5.5 Retention

Keep 60 weekly files, just over a year, which leaves room for a year-over-year view later. The collector deletes older
`events-*.jsonl` files when it starts. Nothing else deletes them.

## 6. Never recorded

Each item lists the field it would come from, so the writer's tests can check that the field is never read:

- **Terminal contents:** `herd_agent_view` output, `herdr agent read`.
- **Herdr's own explanation:** `herdr agent explain` output.
- **Agent `title`:** the terminal title, which can carry prompt or task text.
- **`cwd`, `foreground_cwd`, `pane_id`:** paths and pane handles have no place in a history.
- **Brain `url`, and the token lines in `herd-brain status`:** only the brain's name is recorded.
- **Any secret or credential, or any keychain value:** this includes the GitHub read credential (7.3).
- **Note text of any kind:** ticket titles, bodies and `## Log` tails, review notes, job output.
- **Commit messages and author names or emails.**
- **Release notes, deployment descriptions and status text:** for example the deploy agent's "fail at check.sh". Only the state
  enum is recorded.
- **SSH stderr:** only the `bridge.read` error enum.
- **Client fees and renewal dates:** these stay in the registry, never in the log.

The writer enforces this by construction: it builds each line from typed fields with the patterns in 3.2, never from a copied
object. This ticket's fixture test (`tests/events/fixture.test.ts`) checks that no line in the fixture carries a key from the
list above.

## 7. Sources and their cost

### 7.1 Agent, fleet and brain state: bridge snapshot diffs

The collector diffs each new `FleetState` against the previous one. It gets this from the refresher in `refresh_once`, after the
cache update, and keyed by fleet and by fleet+agent.

- **Cost:** no extra SSH; the bridge already reads every fleet every 10 s, and `brain.mcp` comes from the existing 5-minute slow
  probe. Diffing 30 agents is trivial. Writes are about 2.5 MiB a week.
- **Precision:** 10 s. A state that lasts less than one poll is never seen; that is acceptable for weekly numbers.
- **A failed read is not "fleet down".** When the bridge read fails, the collector writes `bridge.read ok:false` and records no
  fleet or agent changes until a read succeeds. The reader shows that time as a gap.
- **Alternative on the VPS (option b only):** Herdr 0.9.5's socket API has `events.subscribe` with a `pane_agent_status_changed`
  event (`pane_id`, `workspace_id`, `agent_status`; seen in `herdr api schema`, not exercised). It is event-driven with exact
  times, but it gives a pane, not an agent name, so the daemon still needs the roster to map one to the other. Polling
  `herdr agent list` every 10 s, as the bridge does, is the simpler first step.

### 7.2 Ticket transitions

The board is the client's obsidian-pm folder in the vault: `_project.md`, plus `_tasks/*.md` with top-level `id:` and `status:`
in the frontmatter (`src/agent/pm/pm-model.ts`). There are three ways to see a move:

| source | what it gives | cost | gaps |
|---|---|---|---|
| **git history of the board** (`src: git`) | every committed status, with commit time | `git -C <vault> log --format=%H%x09%cI --name-only --since=<cursor> -- <board>/_tasks`, then `git show <sha>:<path>` for each changed task file. One process per new commit plus one per changed file. Incremental: keep the last seen sha per board. The first run backfills up to retention (60 weeks). | None for committed moves, even while the collector was off. Time precision is the commit time, so an auto-commit plugin batches moves to its interval. Two moves of the same ticket inside one commit show as one. |
| **board diff** (`src: board`) | the status as read now, against the last status the collector saw | Re-read the board's task files when the vault watcher reports a change. A small `board-state.json` beside the log keeps the last seen status per ticket. | Only while the collector runs. Moves made while it was off collapse into one transition, timestamped when it is next observed. The first run is a baseline only. |
| **a `status-changed:` frontmatter field** | the writer's own timestamp | Free to read. | Every agent and human that edits a board would have to set it. Lattice cannot enforce that, so it is not a source; at most a later hint. |

Proposal: use git when the board folder is inside a git work tree, and the board diff otherwise. This is chosen per board, never
both (4.4).

Parsing: the collector reads only the top-level scalar `id:` and `status:` keys. It can do that with a small line scanner, or
with `serde_yaml_ng`, which is already in the lock file through `vault-index`. A task it cannot read is skipped and counted, never
guessed. Git is run as the `git` CLI through `std::process::Command`, the way `fleet.rs` runs `ssh`. There is no `git2` in the
tree, and this design adds none. Lattice only reads: `log` and `show`, never a command that writes.

### 7.3 Releases and deploys: GitHub

- **Releases:** `GET /repos/{repo}/releases?per_page=20` for each registered repo, once an hour, with `If-None-Match` (ETag). A
  304 changes nothing, and GitHub does not count an authorized 304 against the rate limit. A new release becomes
  `release.published`, with `ts` = `published_at`, `tag` = `tag_name` and `prerelease`.
- **Deploys (optional):** the pod's deploy agent sets GitHub deployment statuses for `staging` and `production`.
  `GET /repos/{repo}/deployments?environment=<env>&per_page=10` plus `GET .../deployments/{id}/statuses` for each new
  deployment. A finished state becomes `deploy.status`. A status's description is never read into the log (6).
- **Cost:**
  - About 1 to 3 requests per repo per hour, far below the 5,000 an hour an authenticated client gets.
  - A private repo needs a read-only, fine-grained GitHub credential: contents read, plus deployments read for deploys. It is
    stored in the keychain through the existing `secret_set` and never returned to the webview. Its keychain id and any
    command must not contain the word "token" (`docs/BRAINS.md`), so a name like `github-read` fits.
  - The HTTP client already exists: the tree's single `reqwest` 0.13 (D-02, used by `brain-client` and `sync-core`), so this
    adds no new dependency. It does add a new outbound host, `api.github.com`, which belongs in the netpolicy allow list.
- **Not recommended:**
  - `git ls-remote --tags`: it lists tags, not releases, and gives no publish time.
  - release-please PR merges: an indirect signal.

## 8. Collector: Abhi decided (a) (issue #6); built in LCC-19

Both options write the same files with the same schema. Only `src` (`mac`/`vps`) and where the file lives differ, so the reader
(LCC-06) is the same for both and the choice can be changed later.

### 8.1 Option (a): on the Mac, inside Lattice

The collector is a plain workspace crate, `src-tauri/crates/event-log`, which holds the diffing, the writer, rotation, the caps,
retention and the git/board scanners. All of it can be tested with `cargo test` on the herd. It needs a thin hook in
`refresh_once` after the cache update, and a GitHub poller thread.

- **How the reader gets the file:** a new read-only Tauri command, `events_week(week: string) -> Option<String>`. It validates
  `week` against `^\d{4}-W\d{2}$`, reads `<app_data_dir>/events/events-<week>.jsonl` and returns the text, or `null` if the file
  is missing or "too large" over 8 MiB. The webview never sees a path. The command goes in `src-tauri/commands.list` and the
  capability ACL, like the fleet commands, and `pnpm run audit:boundary` must pass.
- **How gaps show:** a run writes `collector.start`, a heartbeat every 300 s, and `collector.stop` on a clean quit. Sleep, a
  crash or a quit without stop all show up as missing heartbeats (9.4). The Clients view shows coverage per week, for example
  "observed 82 % of the week", and lists the gaps.

| pros | cons |
|---|---|
| No change to the VPS; within today's hard rules. | Records only while Lattice runs, so overnight blocked agents are missed whenever the Mac sleeps or the app is closed. |
| Reuses the bridge read that already happens: no new SSH, user or unit. | Agent, fleet and brain history has gaps. Ticket and release numbers do not, because git and GitHub backfill. |
| The same place as the blocked-agent alerts (LCC-03/14), so one process sees each change once. | History is on one machine. A second Mac would keep its own log. |
| Buildable now. The crate is testable on the herd; the hook is Mac-only and small. | Its time precision depends on the bridge's 10 s poll. |

### 8.2 Option (b): a daemon on the VPS

A small service under a dedicated user polls `herdr agent list` and `herd-brain status` for each fleet, the same reads as the
bridge, or subscribes to Herdr events (7.1). It writes the weekly files under its own state directory, for example
`~lattice-events/.local/state/lattice-events/`.

- **Needs a VPS change, which is out of bounds today:** a user, a systemd unit, and a way into each fleet's Herdr. Today that means
  `sudo -iu fleet-<name>`, which is the same privilege question as LCC-10 (the restricted bridge user). Abhi would make these
  changes himself, or authorize them.
- **How the reader gets the file:** Lattice mirrors the current and the previous week's files over the existing bridge with a
  fixed, literal SSH command, for example `stat -c %s <file>; tail -c +<offset> <file>`. `<week>` is validated by the same regex
  and `<offset>` is an integer Rust formats itself. The bytes are appended to the local mirror, and `events_week` (8.1) serves
  them, so the reader code is the same. With LCC-10's restricted user this becomes one allow-listed verb,
  `events-since <week> <offset>`.
- **How gaps show:** the daemon's own `collector.*` lines, so gaps are only daemon downtime. Separately, the mirror's last sync
  time is shown as freshness ("synced 10:42"), which is not a gap in the data.
- **Tickets and releases** could stay on the Mac: they are durable sources with natural ids, so a Mac poller and a VPS daemon
  never double-count. Whether the VPS can read the board's git history at all is an open question (section 11).

| pros | cons |
|---|---|
| Continuous: no gaps from the Mac sleeping or the app being closed. | Needs a user, a unit and fleet access on the VPS: not allowed now, and Abhi's to do. |
| Can use Herdr's event stream for exact agent times. | A second privileged reader of every fleet, beside the bridge; its access has to be designed with LCC-10. |
| History is independent of any one Mac. | More moving parts: a service to update, monitor and keep within its cap. |
| | The Mac still needs a mirror, a freshness signal and an SSH verb. |

### 8.3 Recommendation

**Start with (a). Revisit (b) together with LCC-10.**

- The weekly numbers that matter most for a client, tickets moved and releases, come from git and GitHub. They are exact under
  either option. The Mac's gaps affect only time-in-state for agents, fleets and brains, and the summary shows them as gaps
  rather than hiding them.
- The Mac mini is meant to stay on. With Lattice as a login item, its coverage should be high; the coverage figure will show
  whether it is.
- (b) needs the same VPS change window as the restricted SSH user (LCC-10). Deciding them together keeps every new VPS principal
  in one design. Because the format is the same, switching later is the VPS writing the files and the Mac collector dropping
  its bridge kinds. The reader does not change.

Stop here: no collector is built until Abhi picks an option.

## 9. Reader contract (what LCC-06 builds)

LCC-06 builds a pure TS module with no IO, `src/agent/events/`, tested against `fixtures/events/sample-day.jsonl`. The
Clients view (LCC-02) passes it the week's text from `events_week` and the client from the registry (LCC-01).

### 9.1 Types

```ts
export type EventSource = "mac" | "vps" | "git" | "board" | "github";
export type AgentStatus = "idle" | "working" | "blocked" | "done" | "unknown";
export type BridgeError = "ssh-unreachable" | "ssh-auth" | "remote-failed" | "parse";

interface Base {
  v: 1;
  id: string;
  ts: string; // ISO 8601 UTC, ms, "Z"
  src: EventSource;
  fleet: string | null;
  client?: string; // write-time hint only; never used for joins
  base?: true;
}

export type LatticeEvent =
  | (Base & { kind: "collector.start"; fleet: null; collector: string; app: string; every: number })
  | (Base & { kind: "collector.heartbeat"; fleet: null; collector: string })
  | (Base & { kind: "collector.stop"; fleet: null; collector: string; reason: "quit" | "disabled" })
  | (Base & { kind: "collector.capped"; fleet: null; collector: string })
  | (Base & { kind: "bridge.read"; fleet: null; ok: boolean; error?: BridgeError })
  | (Base & { kind: "fleet.service"; fleet: string; active: boolean })
  | (Base & { kind: "agent.state"; fleet: string; agent: string; from: AgentStatus | null; to: AgentStatus | null })
  | (Base & { kind: "brain.reachable"; fleet: string; brain: string; reachable: boolean })
  | (Base & { kind: "brain.mcp"; fleet: string; brain: string; connected: boolean })
  | (Base & { kind: "ticket.status"; board: string; ticket: string; from: string | null; to: string | null })
  | (Base & { kind: "release.published"; repo: string; tag: string; prerelease: boolean })
  | (Base & {
      kind: "deploy.status";
      repo: string;
      env: "staging" | "production";
      tag: string;
      state: "success" | "failure" | "error" | "inactive";
    });

export interface EventLogRead {
  /** Valid v1 events of known kinds, deduped by id, sorted by (ts, file order). */
  events: LatticeEvent[];
  /** Texts over the 8 MiB file cap (5.4), skipped whole. `events_week` already returns null for those; this counts any that
   *  reach the reader another way. */
  oversizeFiles: number;
  quality: {
    lines: number; // newline-terminated lines read
    accepted: number;
    malformed: number; // not JSON, a blank line, missing or ill-typed fields, a pattern violation, a never-recorded key
    duplicate: number; // a valid line with the same id as an earlier valid line
    unknownKind: number; // v1 but a kind this reader does not know
    newerVersion: number; // v is not 1
  };
}

/** The registry fields the reader joins on (LCC-01's record). */
export interface ClientKeys {
  slug: string;
  fleet: string;
  /** The brain the registry names for this client; brain events are joined on it (9.3). */
  brain: string;
  repo: string;
  board: string;
}

export interface Interval {
  from: string;
  to: string;
}
export interface Gap extends Interval {
  reason: "collector-off" | "bridge-error" | "capped";
}

export interface WeeklyClientSummary {
  client: string;
  fleet: string;
  window: Interval; // [from, to)
  coverage: { observedMs: number; totalMs: number; gaps: Gap[] };
  fleetService: { upMs: number; downMs: number; unknownMs: number; wentDown: number };
  brain: { name: string; reachableMs: number; unreachableMs: number; unknownMs: number; lost: number } | null;
  agents: {
    blocked: { agent: string; episodes: { from: string; to: string | null; observedMs: number }[] }[]; // sorted by agent
    blockedEpisodes: number;
    blockedMs: number; // observed blocked time, all agents
    blockedNow: string[]; // blocked at window end
  };
  tickets: {
    moved: number; // distinct tickets with >= 1 transition in the window
    transitions: number;
    toDone: number;
    byTo: Record<string, number>;
    items: { board: string; ticket: string; from: string | null; to: string | null; ts: string; src: "git" | "board" }[];
  };
  releases: {
    inWindow: { repo: string; tag: string; ts: string; prerelease: boolean }[];
    last: { repo: string; tag: string; ts: string } | null; // latest seen with ts < window end, baselines included
  };
  deploys: Record<"staging" | "production", { success: number; failure: number }>; // failure counts failure + error
}

export function parseEventLog(...texts: string[]): EventLogRead; // one text per weekly file
export function weeklyClientSummary(read: EventLogRead, client: ClientKeys, window: { from: Date; to: Date }): WeeklyClientSummary;
```

### 9.2 Parsing

- Split on `\n`. A final segment with no `\n` after it is dropped, not counted (5.4).
- Each line, in this order. It never throws on one bad line.
  1. `JSON.parse` of an object. Anything else, a blank line included, is `malformed`.
  2. `v`: any value other than 1, or a missing `v`, is `newerVersion`.
  3. The envelope types and patterns (3.1, 3.2) are checked, and any key from the never-recorded list (section 6, for example
     `title`, `cwd`, `pane_id`, `url`, `token`) makes the whole line `malformed`. Such a line comes from a writer bug or a
     hostile writer, so none of it is kept.
  4. `kind`: an unknown kind is `unknownKind`.
  5. The kind's fields and patterns, and `src` fitting the kind: `ticket.status` from `git` or `board`; `release.published`
     and `deploy.status` from `github`; every other kind from `mac` or `vps`. A failure is `malformed`. Extra keys on a known
     kind are ignored, for forward compatibility.
  6. `id` dedupe, **among valid lines only**: a line whose `id` an earlier accepted line already has is `duplicate`. A
     malformed or unknown line claims no id, so it can never hide a later valid copy.
- A text over the 8 MiB file cap is skipped whole and counted in `oversizeFiles`.
- Sort by `(Date.parse(ts), file order)`.

### 9.3 Joining a client

Join on structure, never on `client`:
- Fleet and agent events belong to a client when `fleet === client.fleet`.
- Brain events belong when `fleet === client.fleet` **and** `brain === client.brain`, the brain the registry names, the same
  rule as LCC-01's row builder. A fleet whose events name a different brain gives `brain: null`, never someone else's
  status.
- Release and deploy events belong when `repo === client.repo`.
- Ticket events belong when `board === client.board`.
- `collector.*` and `bridge.read` apply to every client (they define coverage).

### 9.4 Coverage and time in state

- **Window.** All durations are clipped to `[window.from, window.to)`. The caller picks the window. The Clients view uses
  Monday 00:00 to Monday 00:00 in the owner's time zone (America/Chicago), and loads the UTC ISO-week files that overlap it.
- **Collector coverage.** Each `collector.start` or `collector.heartbeat` at time `t` covers from `t` to the earliest of:
  - the next `collector.*` line of the same run;
  - the next `collector.start` of any run;
  - `t + 2 × every`.
  
  `collector.stop` ends coverage at its own `ts`, and `collector.capped` ends it at its `ts` until the next week.
- **Observed.** Observed time is collector coverage minus `bridge.read ok:false` intervals (from a failing read to the next `ok`
  read). Gaps are the rest of the window, each with its reason. Where reasons overlap, `capped` wins over `bridge-error`, which
  wins over `collector-off`.
- **State timelines.** For each key (a fleet's service, a fleet's brain, one agent), the state holds from an event's `ts` until
  the next event for that key. The state at `window.from` is the last event before it, from the loaded files. Time in a state
  counts only observed time; the rest is `unknownMs`.
- **Changes across a gap.** A state that differs after a gap, usually seen in a baseline, counts as one change (`wentDown`,
  `lost`). It is timed at the first observation, because the real time is unknown.
- **Blocked episodes.** An episode runs from a transition to `blocked` (or a window start already blocked) until the agent's
  next status that is not `blocked`, or `null` if it is still blocked at window end. A gap does not end an episode when the
  first observation after the gap is still `blocked`. `observedMs` counts only observed time inside the episode.
- **Tickets and releases ignore coverage.** With `src: git` or `github` they are exact. With `src: board`, moves during a gap are
  already collapsed by the source (7.2).

## 10. Fixture

`fixtures/events/sample-day.jsonl` covers one invented day, 2026-11-03 UTC, for two invented clients, `acme` and `globex`. It is
copied below byte for byte, and `tests/events/fixture.test.ts` checks that the two match. To keep it short, it uses
`every: 21600` (6 h heartbeats). Real runs use 300 s.

What it exercises:
- A clean stop, then a 7-hour gap.
- A 30-minute bridge outage.
- A blocked agent whose episode spans the gap.
- A fleet that went down during the gap and came back up.
- A brain lost during the gap.
- A git backfill of a move made during the gap, appended out of `ts` order, and repeated once as a duplicate.
- A release, a staging deploy and a baseline release from an earlier week.
- One unknown kind, one `v: 2` line and one malformed line.

<!-- fixture:sample-day.jsonl -->
```jsonl
{"v":1,"id":"m1793664000000-0","ts":"2026-11-03T00:00:00.000Z","kind":"collector.start","src":"mac","fleet":null,"collector":"m1793664000000","app":"0.2.0","every":21600}
{"v":1,"id":"m1793664000000-1","ts":"2026-11-03T00:00:00.000Z","kind":"fleet.service","src":"mac","fleet":"acme","client":"acme","base":true,"active":true}
{"v":1,"id":"m1793664000000-2","ts":"2026-11-03T00:00:00.000Z","kind":"brain.reachable","src":"mac","fleet":"acme","client":"acme","base":true,"brain":"acme-brain","reachable":true}
{"v":1,"id":"m1793664000000-3","ts":"2026-11-03T00:00:00.000Z","kind":"agent.state","src":"mac","fleet":"acme","client":"acme","base":true,"agent":"orchestrator","from":null,"to":"idle"}
{"v":1,"id":"m1793664000000-4","ts":"2026-11-03T00:00:00.000Z","kind":"agent.state","src":"mac","fleet":"acme","client":"acme","base":true,"agent":"junior-dev-1","from":null,"to":"working"}
{"v":1,"id":"m1793664000000-5","ts":"2026-11-03T00:00:00.000Z","kind":"fleet.service","src":"mac","fleet":"globex","client":"globex","base":true,"active":true}
{"v":1,"id":"m1793664000000-6","ts":"2026-11-03T00:00:00.000Z","kind":"brain.reachable","src":"mac","fleet":"globex","client":"globex","base":true,"brain":"globex-brain","reachable":true}
{"v":1,"id":"m1793664000000-7","ts":"2026-11-03T00:00:00.000Z","kind":"agent.state","src":"mac","fleet":"globex","client":"globex","base":true,"agent":"orchestrator","from":null,"to":"idle"}
{"v":1,"id":"gh:release:example/acme-pod:v1.3.0","ts":"2026-10-28T16:00:00.000Z","kind":"release.published","src":"github","fleet":"acme","client":"acme","base":true,"repo":"example/acme-pod","tag":"v1.3.0","prerelease":false}
{"v":1,"id":"m1793664000000-8","ts":"2026-11-03T02:10:00.000Z","kind":"agent.state","src":"mac","fleet":"acme","client":"acme","agent":"junior-dev-1","from":"working","to":"blocked"}
{"v":1,"id":"m1793664000000-9","ts":"2026-11-03T03:40:00.000Z","kind":"agent.state","src":"mac","fleet":"acme","client":"acme","agent":"junior-dev-1","from":"blocked","to":"working"}
{"v":1,"id":"m1793664000000-10","ts":"2026-11-03T06:00:00.000Z","kind":"collector.heartbeat","src":"mac","fleet":null,"collector":"m1793664000000"}
{"v":1,"id":"m1793664000000-11","ts":"2026-11-03T07:15:00.000Z","kind":"bridge.read","src":"mac","fleet":null,"ok":false,"error":"ssh-unreachable"}
{"v":1,"id":"m1793664000000-12","ts":"2026-11-03T07:45:00.000Z","kind":"bridge.read","src":"mac","fleet":null,"ok":true}
{"v":1,"id":"git:0000000000000000000000000000000000000c01:PM/Acme Board:ACME-12","ts":"2026-11-03T09:05:00.000Z","kind":"ticket.status","src":"git","fleet":"acme","client":"acme","board":"PM/Acme Board","ticket":"ACME-12","from":"in-progress","to":"review"}
{"v":1,"id":"git:0000000000000000000000000000000000000c02:PM/Acme Board:ACME-12","ts":"2026-11-03T10:30:00.000Z","kind":"ticket.status","src":"git","fleet":"acme","client":"acme","board":"PM/Acme Board","ticket":"ACME-12","from":"review","to":"done"}
{"v":1,"id":"git:0000000000000000000000000000000000000c02:PM/Acme Board:ACME-14","ts":"2026-11-03T10:30:00.000Z","kind":"ticket.status","src":"git","fleet":"acme","client":"acme","board":"PM/Acme Board","ticket":"ACME-14","from":"todo","to":"in-progress"}
{"v":1,"id":"m1793664000000-13","ts":"2026-11-03T11:00:00.000Z","kind":"agent.state","src":"mac","fleet":"acme","client":"acme","agent":"orchestrator","from":"idle","to":"blocked"}
{"v":1,"id":"m1793664000000-14","ts":"2026-11-03T12:00:00.000Z","kind":"collector.heartbeat","src":"mac","fleet":null,"collector":"m1793664000000"}
{"v":1,"id":"gh:release:example/acme-pod:v1.4.0","ts":"2026-11-03T12:20:00.000Z","kind":"release.published","src":"github","fleet":"acme","client":"acme","repo":"example/acme-pod","tag":"v1.4.0","prerelease":false}
{"v":1,"id":"gh:deploy:example/acme-pod:1001","ts":"2026-11-03T12:30:00.000Z","kind":"deploy.status","src":"github","fleet":"acme","client":"acme","repo":"example/acme-pod","env":"staging","tag":"v1.4.0","state":"success"}
{"v":1,"id":"m1793664000000-15","ts":"2026-11-03T13:00:00.000Z","kind":"collector.stop","src":"mac","fleet":null,"collector":"m1793664000000","reason":"quit"}
{"v":1,"id":"m1793736000000-0","ts":"2026-11-03T20:00:00.000Z","kind":"collector.start","src":"mac","fleet":null,"collector":"m1793736000000","app":"0.2.0","every":21600}
{"v":1,"id":"m1793736000000-1","ts":"2026-11-03T20:00:00.000Z","kind":"fleet.service","src":"mac","fleet":"acme","client":"acme","base":true,"active":true}
{"v":1,"id":"m1793736000000-2","ts":"2026-11-03T20:00:00.000Z","kind":"brain.reachable","src":"mac","fleet":"acme","client":"acme","base":true,"brain":"acme-brain","reachable":false}
{"v":1,"id":"m1793736000000-3","ts":"2026-11-03T20:00:00.000Z","kind":"agent.state","src":"mac","fleet":"acme","client":"acme","base":true,"agent":"orchestrator","from":null,"to":"blocked"}
{"v":1,"id":"m1793736000000-4","ts":"2026-11-03T20:00:00.000Z","kind":"agent.state","src":"mac","fleet":"acme","client":"acme","base":true,"agent":"junior-dev-1","from":null,"to":"working"}
{"v":1,"id":"m1793736000000-5","ts":"2026-11-03T20:00:00.000Z","kind":"fleet.service","src":"mac","fleet":"globex","client":"globex","base":true,"active":false}
{"v":1,"id":"m1793736000000-6","ts":"2026-11-03T20:00:00.000Z","kind":"brain.reachable","src":"mac","fleet":"globex","client":"globex","base":true,"brain":"globex-brain","reachable":true}
{"v":1,"id":"m1793736000000-7","ts":"2026-11-03T20:00:00.000Z","kind":"agent.state","src":"mac","fleet":"globex","client":"globex","base":true,"agent":"orchestrator","from":null,"to":"idle"}
{"v":1,"id":"git:0000000000000000000000000000000000000c03:PM/Acme Board:ACME-14","ts":"2026-11-03T15:00:00.000Z","kind":"ticket.status","src":"git","fleet":"acme","client":"acme","board":"PM/Acme Board","ticket":"ACME-14","from":"in-progress","to":"review"}
{"v":1,"id":"git:0000000000000000000000000000000000000c03:PM/Acme Board:ACME-14","ts":"2026-11-03T15:00:00.000Z","kind":"ticket.status","src":"git","fleet":"acme","client":"acme","board":"PM/Acme Board","ticket":"ACME-14","from":"in-progress","to":"review"}
{"v":1,"id":"m1793736000000-8","ts":"2026-11-03T22:00:00.000Z","kind":"fleet.service","src":"mac","fleet":"globex","client":"globex","active":true}
{"v":1,"id":"m1793736000000-9","ts":"2026-11-03T23:00:00.000Z","kind":"agent.state","src":"mac","fleet":"acme","client":"acme","agent":"orchestrator","from":"blocked","to":"idle"}
{"v":1,"id":"m1793736000000-10","ts":"2026-11-03T23:10:00.000Z","kind":"cost.sample","src":"mac","fleet":"acme","client":"acme","usd":1.25}
{"v":2,"id":"m0-0","ts":"2026-11-03T23:20:00.000Z","kind":"agent.state","src":"mac","fleet":"acme"}
{"v":1,"id":"m1793736000000-99","ts":"2026-11-03T23:30:00.000Z","kind":"agent.st
```
<!-- /fixture -->

The last line is newline-terminated in the file, so it counts as `malformed` rather than being dropped as a torn final line.

### 10.1 Expected results (LCC-06's test targets)

These were computed with a throwaway reference implementation of 9.2 to 9.4 and checked by hand.

`parseEventLog(fixture).quality`:
`{ lines: 37, accepted: 33, malformed: 1, duplicate: 1, unknownKind: 1, newerVersion: 1 }`, and `oversizeFiles` 0. The
dedupe-after-validation order (9.2) gives the same counts here, because the fixture's duplicate is a valid line.

The window is `2026-11-03T00:00:00.000Z` to `2026-11-04T00:00:00.000Z`, so `totalMs` = 86,400,000. Coverage is the same for both
clients:
- `observedMs` = 59,400,000 (16.5 h).
- Gap: `07:15` to `07:45`, reason `bridge-error`.
- Gap: `13:00` to `20:00`, reason `collector-off`.

**acme** (`fleet: acme`, `brain: acme-brain`, `repo: example/acme-pod`, `board: PM/Acme Board`):
- `fleetService`: up 59,400,000; down 0; unknown 27,000,000; `wentDown` 0.
- `brain` (`acme-brain`): reachable 45,000,000 (12.5 h); unreachable 14,400,000 (4 h, from the 20:00 baseline); unknown
  27,000,000; `lost` 1.
- `agents.blocked`:
  - `junior-dev-1`: one episode, `02:10` to `03:40`, `observedMs` 5,400,000.
  - `orchestrator`: one episode, `11:00` to `23:00`, `observedMs` 18,000,000 (2 h before the gap plus 3 h after).
  - Totals: `blockedEpisodes` 2, `blockedMs` 23,400,000, `blockedNow` [].
- `tickets`: `moved` 2; `transitions` 4; `toDone` 1; `byTo` `{ review: 2, done: 1, "in-progress": 1 }`. The items, in `ts` order:
  1. ACME-12: in-progress to review, 09:05.
  2. ACME-12: review to done, 10:30.
  3. ACME-14: todo to in-progress, 10:30.
  4. ACME-14: in-progress to review, 15:00, during the gap but exact (`src: git`).
- `releases`: `inWindow` is `v1.4.0` at 12:20; `last` is `v1.4.0`.
- `deploys`: staging `{ success: 1, failure: 0 }`; production `{ success: 0, failure: 0 }`.

**globex** (`fleet: globex`, `brain: globex-brain`, `repo: example/globex-pod`, `board: PM/Globex Board`):
- `fleetService`: up 52,200,000 (14.5 h); down 7,200,000 (20:00 to 22:00); unknown 27,000,000; `wentDown` 1.
- `brain` (`globex-brain`): reachable 59,400,000; unreachable 0; unknown 27,000,000; `lost` 0.
- `agents`: no blocked episodes; `blockedNow` [].
- `tickets`: all zero, no items.
- `releases`: `inWindow` [], `last` null.
- `deploys`: all zero.

## 11. Open questions

1. **Collector placement:** Abhi decides between (a) on the Mac and (b) a VPS daemon (section 8). Recommended: (a) now, with (b)
   reconsidered alongside LCC-10.
2. **Where client boards live:** is each client's board folder in the owner's vault, and is that vault a git work tree on the
   Mac? This decides git versus board diff (7.2). It also decides whether option (b) could ever collect tickets.
3. **GitHub read credential:** is a fine-grained, read-only credential for the client repos acceptable in the Mac keychain, and
   which repos? Without it, private repos give no release history, and "last release" stays an input to LCC-02, as LCC-01
   planned.
4. **Week boundary:** Monday 00:00 America/Chicago is assumed for the weekly summary. Confirm, or name another.

## 12. After the decision (not part of LCC-05)

- **(a)** A collector ticket: the `event-log` crate (writer, diff, rotation, retention, caps, lock, git/board scanner), `cargo test`
  on the herd, then the Mac-only hook in `refresh_once`, `events_week` and the GitHub poller. Rebase onto the posted base, since
  `fleet.rs` is in the stale set.
- **(b)** A design ticket for the daemon's user, unit and fleet access, with LCC-10. Then the mirror verb on the Mac.
- **LCC-06** does not wait on either: it builds the reader and summary against the fixture now.
