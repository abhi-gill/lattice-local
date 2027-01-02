# Ask your agent to install Lattice (local-first)

This file is written for a coding agent (Claude Code, Codex, Cursor, or similar) running in a
terminal on the Mac where Lattice should be installed. A person can follow it by hand too.

To use it, give your agent this prompt:

> Read ASK_AGENT_TO_INSTALL.md in the repo and follow it to install Lattice on this Mac. Stop and
> ask me whenever it says to.

## What you are installing

Lattice (local-first) is a macOS desktop app (Tauri 2: Rust and Svelte) that manages local Herdr
agent herds under `~/herd-*`, their read-only Herd Inbox (`~/.local/share/herd/inbox`), and the
local or remote HTTPS MCP brains they connect to. It pairs directly with
[`herdr-fleet-local`](https://github.com/abhi-gill/herdr-fleet-local) and
[`brain-vault-local`](https://github.com/abhi-gill/brain-vault-local).

- **Zero SSH / zero VPS:** this repository contains no SSH bridge or remote fleet config.
- **Both local and remote brains:** local herds can connect to loopback HTTP brains
  (`http://127.0.0.1:<port>/mcp`), local stdio brains, or remote HTTPS brains (`https://.../mcp`),
  and you can switch brains per herd from the Fleets board.

## Rules for the agent

1. macOS only. If `uname` does not print `Darwin`, stop and say so.
2. Never ask for, read, print or store a password, token or key. When macOS shows a password or
   Keychain prompt, tell the person what it is for and let them answer it on screen.
3. Do not use `sudo`. Nothing here needs it. If a step seems to, stop and ask.
4. Do not change `~/.ssh`, shell profiles, or any existing `~/herd-*` folder.
5. Do not install a system package (Homebrew, Xcode tools, Rust, Node) without telling the
   person what you are about to install and getting a yes.
6. Run each check before its step. If a check already passes, skip the step.
7. If a step fails twice, stop and report the exact command and its last 30 lines of output.
   Do not work around it.

## Step 1: check the prerequisites

Run all of these and report which ones fail before installing anything.

| Needs | Check | If missing (ask first) |
|---|---|---|
| macOS 12 or later | `sw_vers -productVersion` | Cannot continue |
| Xcode Command Line Tools | `xcode-select -p` | `xcode-select --install`, then the person finishes the dialog |
| Rust, through rustup | `rustup --version` | `curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs \| sh -s -- -y`, then `source "$HOME/.cargo/env"` |
| Node 22 or later | `node --version` | Install Node 22 with the person's usual tool (Homebrew, nvm, fnm, volta) |
| pnpm 10 | `pnpm --version` | `corepack enable && corepack prepare pnpm@10.12.4 --activate` |
| python3 | `python3 --version` | Comes with the Command Line Tools |
| About 10 GB free disk | `df -h ~` | Ask the person to free space |

The Rust version is pinned in `rust-toolchain.toml` (1.90.0). rustup installs it automatically on
the first build. Use rustup's Rust, not Homebrew's `rust` package.

## Step 2: get the source

```bash
mkdir -p ~/Github
cd ~/Github
[ -d lattice-local ] || git clone https://github.com/abhi-gill/lattice-local.git lattice-local
cd lattice-local
git checkout main
git pull --ff-only
```

If `~/Github/lattice-local` already exists with uncommitted changes, stop and ask before pulling.

## Step 3: install the dependencies

```bash
cd ~/Github/lattice-local
pnpm install --frozen-lockfile
```

## Step 4 (recommended): create the local signing certificate

```bash
pnpm mac:signing:setup
```

This creates a self-signed code-signing certificate named `Lattice Local Dev` in the login keychain
so macOS Keychain "Always Allow" approvals survive rebuilds without an Apple Developer account.
macOS may prompt for the login password while creating it; let the person answer on screen.

## Step 5: build, install and launch

```bash
cd ~/Github/lattice-local
pnpm mac:install
```

`pnpm mac:install` builds a release `Lattice.app`, quits any running copy, replaces
`/Applications/Lattice.app`, pins it to the Dock, and opens it. The first build takes roughly 10 to
20 minutes.

## Step 6: verify

1. App version:
   ```bash
   defaults read /Applications/Lattice.app/Contents/Info CFBundleShortVersionString
   ```
2. Running process:
   ```bash
   pgrep -fl /Applications/Lattice.app/Contents/MacOS/
   ```

## What the person will see

- **Fleets:** one row per `~/herd-<name>` folder on this Mac, with a **Switch** button to point a
  herd at any local or remote brain, an **Inbox** jump button, and **+ New local herd** (configure
  your own fleet-config git repo URL such as [`herdr-fleet-local`](https://github.com/abhi-gill/herdr-fleet-local)
  and local checkout path inside the panel).
- **Inbox:** strictly read-only view of `~/.local/share/herd/inbox`.
- **Brains:** add and manage any local (loopback HTTP such as [`brain-vault-local`](https://github.com/abhi-gill/brain-vault-local)
  on `http://127.0.0.1:8080/mcp`, or stdio) and remote HTTPS MCP brains.

## Updating later

```bash
cd ~/Github/lattice-local
git pull --ff-only
pnpm install --frozen-lockfile
pnpm mac:install
```
