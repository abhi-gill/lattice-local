# Releases

Lattice can be released as a signed macOS app. By default this repository disables updater artifacts
(`createUpdaterArtifacts: false`) and ships no personal signing key or release feed URL. Forks that
want auto-updates configure their own minisign key and HTTPS `latest.json` feed (`docs/UPDATER.md`).
Versions follow semantic versioning and are decided by the conventional commit messages on `main`.

## How a release happens (automatic)

1. Work lands on `main` as conventional commits (`feat(scope): ...`, `fix(scope): ...`, `docs`, `test`, `chore`, `refactor`,
   `perf`, `ci`). While the app is below 1.0, a `feat` bumps the minor number and a `fix` the patch number; a breaking change
   (`feat!:` or a `BREAKING CHANGE:` footer) also bumps the minor number. `docs`, `test`, `chore`, `refactor` and `ci` alone
   open no release.
2. On every push to `main`, `.github/workflows/release-please.yml` runs release-please. It keeps **one release PR** open,
   titled `chore(release): vX.Y.Z`. The PR changes exactly these files and nothing else:
   `package.json`, `src-tauri/tauri.conf.json`, `src-tauri/Cargo.toml`, the `lattice` entry of `src-tauri/Cargo.lock`,
   `CHANGELOG.md` and `.release-please-manifest.json`. Read the changelog in the PR: it is the release notes.
3. **Merging that PR is the release decision.** On merge, release-please creates the `vX.Y.Z` tag and a GitHub release in this
   repository, then the same workflow checks that the four version files equal the tag (`scripts/check-versions.mjs --tag`)
   and starts `release.yml` for the tag with `gh workflow run release.yml --ref vX.Y.Z`.
4. `release.yml` builds both architectures, and **when the Apple and minisign secrets exist** signs, notarizes, staples and
   publishes to the repository's GitHub Releases (which updates `latest.json`). Without the full secret set it builds unsigned
   artifacts, uploads them as workflow artifacts, and publishes nothing.

Why the workflow starts `release.yml` itself: a tag created with the default `GITHUB_TOKEN` does not trigger a `push: tags`
workflow, but a `workflow_dispatch` that `GITHUB_TOKEN` starts does run. So no personal access token, App token or new secret is
involved. `release.yml` therefore also accepts a dispatch whose ref is a `v*` tag (and then does not run the feed-only
`verify-published-update` job, which stays for manual dispatches on a branch).

The release PR is opened with `GITHUB_TOKEN`, so GitHub does not start `ci` on it by itself; the workflow dispatches `ci.yml` on
the release branch. `ci` also runs `scripts/check-versions.mjs`, which fails when `package.json`, `tauri.conf.json`,
`Cargo.toml` and `Cargo.lock` disagree.

One setting is needed once in repository settings (not a secret): *Settings > Actions > General > Workflow permissions >
Allow GitHub Actions to create and approve pull requests*. Without it the release-please step fails and nothing is created.

## Cutting a release by hand

Use this when the automation is unavailable or you want a version it would not choose. On a Mac, from a clean `main`:

```bash
pnpm mac:release patch        # 0.1.0 -> 0.1.1 (also: minor, major, or an explicit X.Y.Z; --current releases the version already set)
```

`scripts/release-mac.sh` bumps the version files, builds `Lattice.app` and a DMG, tags, pushes, attaches the DMG to a GitHub
release on this repository and installs the build locally. It does not publish the updater feed; `release.yml` does that when the
tag is pushed.

**After a hand release, tell release-please**, or its next PR will propose a version that already exists: set
`.release-please-manifest.json` to the released version (`{".": "X.Y.Z"}`) in a `chore(release): record vX.Y.Z` commit on `main`,
and check `node scripts/check-versions.mjs` passes.

## Rolling back

If you enable the updater in a fork, the updater offers whatever `latest.json` on your configured
release feed points at, so a rollback is a change to that feed:

1. Find the last good release (each release carries the signed `.app.tar.gz`, its `.sig` and a
   `latest.json`).
2. Make the feed point at it again: either delete or mark as pre-release the bad release so
   `releases/latest/download/latest.json` serves the previous one, or upload the previous release's
   `latest.json` over the bad one. Check with
   `curl -fsSL https://github.com/<owner>/<repo>/releases/latest/download/latest.json` (the
   `version` and signatures must be the good release's).
3. Installed apps that already updated to the bad version will not downgrade by themselves (an updater only moves forward). Ship
   the fix as a **new, higher version** (`fix:` commit, then the normal release PR), and use step 2 only to stop further installs
   of the bad one.
4. Do not delete or move the `vX.Y.Z` tag of a published release; record the bad version in `CHANGELOG.md` by the fix's entry.

## Files

| File | Role |
|---|---|
| `.github/workflows/release-please.yml` | release PR, tag, and the start of `release.yml` |
| `release-please-config.json`, `.release-please-manifest.json` | which files carry the version, the changelog sections, the last released version |
| `.github/workflows/release.yml` | build, sign, notarize, publish (unchanged apart from accepting a tag dispatch) |
| `scripts/check-versions.mjs` | the four version files agree (and match a tag); run by `ci` |
| `scripts/release-mac.sh` | the by-hand release |
