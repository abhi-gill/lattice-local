//! A throwaway on-disk vault for the two-machine convergence harness (plan 03-03, SYNC-01/05).
//!
//! `TempVault` is pure filesystem fixture code — fully implemented here (it is the oracle, not the
//! system under test). It wraps a `tempfile` dir behind `vault-fs`'s `VaultRoot`, records its own
//! writes in a `WriteLog` (the same watcher echo-suppression the engine uses, D-01), and exposes
//! `tree_hashes()` — a byte-exact blake3 map of the vault — so the harness can assert two machines
//! converged to identical bytes (D-14 lossless invariant).

use std::collections::BTreeMap;
use std::path::Path;

use sync_core::DeviceId;
use tempfile::TempDir;
use vault_fs::{atomic_write, hex_sha256, VaultPath, VaultRoot, WriteLog};

/// One machine's vault: a temp dir + a validated `VaultRoot`, a `WriteLog` of our own writes, and a
/// stable per-vault `DeviceId` (the version-vector key, D-14).
pub struct TempVault {
    dir: TempDir,
    root: VaultRoot,
    write_log: WriteLog,
    device: DeviceId,
}

impl Default for TempVault {
    fn default() -> Self {
        Self::new()
    }
}

impl TempVault {
    pub fn new() -> Self {
        let dir = tempfile::Builder::new()
            .prefix("lattice-vault-")
            .tempdir()
            .expect("create temp vault dir");
        let root = VaultRoot::new(dir.path()).expect("canonical vault root");
        Self { dir, root, write_log: WriteLog::new(), device: DeviceId::generate() }
    }

    pub fn device(&self) -> &DeviceId {
        &self.device
    }

    pub fn root(&self) -> &VaultRoot {
        &self.root
    }

    pub fn path(&self) -> &Path {
        self.dir.path()
    }

    /// The write log of our own edits — the harness/engine consults this to drop watcher self-echoes.
    pub fn write_log(&self) -> &WriteLog {
        &self.write_log
    }

    /// A user edit: write `bytes` verbatim to `rel` (creating parent dirs) and record the write so
    /// the watcher treats it as local, not remote. A real change the version vector bumps in 03-08.
    pub fn write_note(&self, rel: &str, bytes: &[u8]) {
        let vp = VaultPath::parse(rel).expect("vault-relative path");
        let abs = self.root.path().join(vp.as_path());
        if let Some(parent) = abs.parent() {
            std::fs::create_dir_all(parent).expect("create parent dirs");
        }
        atomic_write(&abs, bytes).expect("atomic write");
        self.write_log.record(rel, &hex_sha256(bytes));
    }

    /// Read the raw bytes of `rel`.
    pub fn read_note(&self, rel: &str) -> Vec<u8> {
        let vp = VaultPath::parse(rel).expect("vault-relative path");
        std::fs::read(self.root.path().join(vp.as_path())).expect("read note")
    }

    /// rel-path (forward-slash) -> blake3 hex of the file bytes, for byte-exact convergence
    /// assertions. Dotfiles/dirs (`.git`, `vault-fs` temp files) are skipped so a git-backed vault
    /// compares on content, not on the provider's bookkeeping.
    pub fn tree_hashes(&self) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        walk(self.root.path(), self.root.path(), &mut out);
        out
    }

    /// Lossless conflict copies (D-14): `Note (conflict <device> <ISO8601>).md` files present on disk.
    pub fn conflict_files(&self) -> Vec<String> {
        self.tree_hashes()
            .into_keys()
            .filter(|p| p.contains("(conflict "))
            .collect()
    }
}

/// Recursively hash every non-dotfile under `dir`, keyed by its path relative to `base`.
fn walk(base: &Path, dir: &Path, out: &mut BTreeMap<String, String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue; // skip .git and vault-fs `.lattice-tmp-*` temp files
        }
        let path = entry.path();
        if path.is_dir() {
            walk(base, &path, out);
        } else if path.is_file() {
            let bytes = std::fs::read(&path).unwrap_or_default();
            let rel = path
                .strip_prefix(base)
                .expect("entry under base")
                .to_string_lossy()
                .replace('\\', "/");
            out.insert(rel, blake3::hash(&bytes).to_hex().to_string());
        }
    }
}
