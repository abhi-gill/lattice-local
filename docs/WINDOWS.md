# Windows Bring-up Checklist (DIST-04 / DIST-05)

**STATUS: DEFERRED / owner-gated - not built in Phase 6.**

Nothing in this repo currently builds for Windows. Requirements DIST-04 (Authenticode signed
build) and DIST-05 (cross-platform CI definition-of-done) remain **open** in REQUIREMENTS.md until
an owner provisions the items below. This mirrors how macOS signing is owner-gated (see
[`OWNER-SETUP.md`](OWNER-SETUP.md)). The goal is that Windows is a packaging/signing/QA effort,
not a rewrite. Document secret NAMES only; never commit values.

## 1. Owner prerequisites

- [ ] Windows 10/11 x64 machine or a `windows-latest` CI runner, plus a **clean VM** for
      first-launch and SmartScreen checks.
- [ ] A signing identity. Three options documented by Tauri (v2.tauri.app/distribute/sign/windows):
  - [ ] **OV/EV certificate via `signtool`**: set `bundle.windows.certificateThumbprint`,
        `digestAlgorithm: "sha256"`, and `timestampUrl`. CI secrets: `WINDOWS_CERTIFICATE`
        (base64 .pfx) and `WINDOWS_CERTIFICATE_PASSWORD`.
  - [ ] **Azure Artifact Signing** (formerly Trusted Signing) via `bundle.windows.signCommand`
        with `artifact-signing-cli`. CI secrets: `AZURE_CLIENT_ID`, `AZURE_TENANT_ID`,
        `AZURE_CLIENT_SECRET`.
  - [ ] **Azure Key Vault** with `relic` via `signCommand`.
- [ ] Confirm eligibility and pricing yourself. As of early 2026: about $9.99/month for 5,000
      signatures; individuals in US/Canada, organizations in US/Canada/EU/UK. This information is
      short-lived; verify before committing.
- [ ] Always timestamp signatures.

## 2. SmartScreen policy

Microsoft removed EV's special SmartScreen treatment in 2024. **EV no longer bypasses
SmartScreen**; OV and EV certificates both build reputation over time.

- [ ] Before claiming "launches past SmartScreen", state an explicit acceptance policy:
      reputation warm-up versus managed-signing trust (Artifact Signing).
- [ ] Verify on the clean VM and record the observed behavior.

## 3. Code and config work (small)

- [ ] `src-tauri/tauri.conf.json`: add `nsis`/`msi` to `bundle.targets` (currently `app`, `dmg`),
      add `bundle.windows` signing keys, WebView2 install mode, and a `.ico` icon.
- [ ] `release.yml`: add a `release-windows` job mirroring `release-macos` (Windows updater
      bundle `.nsis.zip`/`.msi`).
- [ ] Updater manifest needs `windows-x86_64` platform entries. The monotonic-version check
      (DIST-03) is platform-neutral Rust.
- [ ] Re-check `scripts/audit-updater-config.mjs` and `scripts/verify-signed-artifacts.sh` for
      macOS-only assumptions.
- [ ] Extend the `ci.yml` matrix beyond `macos-15`.
- [ ] Audit list:
  - [ ] path separators (`\`)
  - [ ] case-insensitive filesystem assumptions
  - [ ] `write.rs` temp+rename semantics (`ReplaceFile` behavior when the target is open)
  - [ ] `open_external`
  - [ ] Only one `#[cfg(windows)]` exists today (`brain-client/src/transport.rs`)
  - [ ] **Playwright WebKit is mac-only**: Windows e2e needs Chromium/WebView2 or `tauri-driver`
- [ ] Set `core.autocrlf false` for the pinned vault clone so byte-stability is not broken by
      line-ending conversion.

## 4. Windows keychain size limit

Windows Credential Manager caps `CredentialBlobSize` at `CRED_MAX_CREDENTIAL_BLOB_SIZE` =
5*512 = **2560 bytes**. The `keyring` crate stores UTF-16, so that is roughly 1,280 characters.
Phase 4 brain bearer tokens and OAuth access/refresh tokens can exceed it.

- [ ] Choose one approach:
  - [ ] **Chunking**: numbered entries (`<account>#0..n`) with atomic reassembly and redaction
        coverage; or
  - [ ] **Wrapping key**: store a key in Credential Manager and the ciphertext in app data.
- [ ] Add a Windows test that writes and reads a ~4 KB secret and confirms it never reaches the
      webview or logs.

## 5. DIST-05 definition of done (both OSes)

Run against the pinned vault clone on macOS and Windows:

- [ ] OKF notes round-trip byte-stable
- [ ] wikilinks/backlinks resolve
- [ ] `MOCs/` Bases render
- [ ] `HowThisWorks.canvas` renders
- [ ] git sync converges
- [ ] a configured brain answers a recall

Several of these depend on Phases 2, 3, 5 (Bases, canvas, git, plugin-compat), which are not
built. **DIST-05 cannot close until those land.**

## 6. Dependencies and phase gating

| Item | Needs | Gate |
|------|-------|------|
| DIST-04 signed build | Sections 1-3 plus Phase 0 updater loop | Owner provisions signing identity |
| Token storage on Windows | Phase 4 brain/OAuth tokens | Section 4 approach chosen and tested |
| DIST-05 CI DoD | Phases 2, 3, 5 | Those phases complete |

**What Phase 6 already did to keep this cheap:** new Phase 6 code is OS-neutral (no `node:path`,
POSIX path handling, no `Date.parse`).
