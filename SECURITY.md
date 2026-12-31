# Security Policy

## Supported Versions

| Version | Supported |
| --- | --- |
| `0.0.x` | Yes |

## Reporting a Vulnerability

**Please do not report security vulnerabilities through public GitHub issues or pull requests.**

Report suspected vulnerabilities privately using GitHub Private Vulnerability Reporting:

- https://github.com/abhi-gill/lattice-local/security/advisories/new

### What to include

- The affected component, file path, or Tauri IPC command
- Clear reproduction steps or a minimal proof of concept
- Potential security impact (for example: credential exposure, SSRF, IPC boundary bypass, or arbitrary command execution)
- Suggested fix or mitigation, if you have one

### Response & Disclosure

- We aim to acknowledge new reports within **72 hours**.
- After triage and validation, we will coordinate a fix and release before publishing any public advisory.

## Security Boundaries & Scope

Lattice (Local-First) is designed around these core security invariants:

- **Tauri isolation & strict allowlist:** privileged I/O runs only in Rust (`src-tauri/`). The webview runs under Tauri's isolation pattern with a strict CSP and a 5-way-checked IPC allowlist (`src-tauri/commands.list`).
- **OS-keychain-only secrets:** credentials are stored only in the OS keychain via the `secrets` crate and are never returned to the webview, written to config files, or logged. There is no secret-getter IPC command.
- **Per-brain isolation & SSRF defense:** brain endpoints are validated by `brain_client::netpolicy::validate_endpoint` (HTTPS or loopback HTTP only; metadata and link-local addresses blocked; HTTP redirects never followed).
- **Safe subprocess execution:** local herd management runs via `Command::new` with validated argv slices and never invokes a shell (`sh -c`).
- **Read-only inbox access:** the Herd Inbox reader opens mailbox data strictly read-only.
- **Release signing & updater:** community builds are ad-hoc signed without bundled updater credentials (`createUpdaterArtifacts: false`). Forks that enable auto-updates must configure their own minisign key and HTTPS feed (`docs/UPDATER.md`), which `scripts/audit-updater-config.mjs` enforces.

### Out of Scope

- Security issues in third-party external MCP servers, local herds, or user-configured fleet-config git repositories
- macOS Gatekeeper warnings on ad-hoc signed, non-notarized community DMGs
- Vulnerabilities requiring prior local root or full compromise of the user's macOS session
