//! Brokered filesystem effects (`plugin_fs`, 05-07). Scoped raw/vault I/O that reuses the hardened
//! `vault-fs` machinery (`VaultPath`, `check_allowed_resolved`, `atomic_write`, `WriteLog`) rather
//! than re-deriving any path scoping (D-07). Identity is the per-activation token (D-05): every op
//! resolves the token in the `TokenTable`, then evaluates the effect **deny > allow** in Rust.
//!
//! Denials (all map to `PluginError::Denied`, so the webview learns nothing): `..`, absolute paths,
//! symlink escape, the vault-fs `.git`/`.env` deny-list, `.obsidian` WRITES (vault-fs), and OTHER
//! plugins' dirs. The single carve-out is the plugin's OWN `<vault>/.obsidian/plugins/<id>/` dir,
//! where `.obsidian` writes are permitted (the dir's symlink scope is still re-verified). All content
//! writes go through `atomic_write` + `WriteLog` so the vault watcher suppresses the self-echo and an
//! open buffer never shows a phantom external-change conflict (Pitfall 7).

use crate::grants::Resource;
use crate::PluginError;
use crate::token::{Activation, TokenTable};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::{Component, PathBuf};
use vault_fs::{
    atomic_write, check_allowed, check_allowed_resolved, hex_sha256, Access, VaultPath, VaultRoot,
    WriteLog,
};

/// Multiplexed filesystem op (the full adapter surface, Pattern 6). Deserialized from the wire
/// `FsOp` Value that `plugins.rs` forwards; the overlapping variants share the wire field names so a
/// real `plugin_fs` call round-trips, and the extra variants (`readBinary`/`writeBinary`/`append`/
/// `stat`/`rmdir`/`copy`) are reachable once the TS facade sends them.
#[derive(Debug, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
enum FsOp {
    Read { path: String },
    ReadBinary { path: String },
    Write { path: String, contents: String },
    WriteBinary { path: String, contents: Vec<u8> },
    Append { path: String, contents: String },
    Exists { path: String },
    Stat { path: String },
    List { path: String },
    Mkdir { path: String },
    Rmdir { path: String },
    Remove { path: String },
    Rename { from: String, to: String },
    Copy { from: String, to: String },
}

/// `plugin_fs` broker entry. `root`/`write_log` are passed by the command layer (05-05's uniform
/// broker signature was extended here, plus the single delegating call line in `plugins.rs` — crate
/// `lib.rs` and the register-once surface are untouched).
pub fn handle(
    table: &TokenTable,
    token: &str,
    op: &Value,
    root: &VaultRoot,
    write_log: &WriteLog,
) -> Result<Value, PluginError> {
    // Identity first (D-05): an unknown/revoked token resolves to nothing => deny.
    let act = table.by_token(token).ok_or(PluginError::Denied)?;
    let op: FsOp = serde_json::from_value(op.clone()).map_err(|_| PluginError::Invalid("op"))?;

    match op {
        FsOp::Read { path } => {
            let (abs, _) = resolve_one(&act, root, &path, Access::Read)?;
            let bytes = std::fs::read(&abs).map_err(io)?;
            let text = String::from_utf8(bytes).map_err(|_| PluginError::Invalid("not text"))?;
            Ok(json!({ "contents": text }))
        }
        FsOp::ReadBinary { path } => {
            let (abs, _) = resolve_one(&act, root, &path, Access::Read)?;
            let bytes = std::fs::read(&abs).map_err(io)?;
            Ok(json!({ "bytes": bytes }))
        }
        FsOp::Write { path, contents } => {
            write_through(&act, root, write_log, &path, contents.as_bytes())?;
            Ok(json!({}))
        }
        FsOp::WriteBinary { path, contents } => {
            write_through(&act, root, write_log, &path, &contents)?;
            Ok(json!({}))
        }
        FsOp::Append { path, contents } => {
            let (abs, rel) = resolve_one(&act, root, &path, Access::Write)?;
            let mut bytes = match std::fs::read(&abs) {
                Ok(b) => b,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
                Err(e) => return Err(io(e)),
            };
            bytes.extend_from_slice(contents.as_bytes());
            atomic_write(&abs, &bytes).map_err(vault_denied_or_io)?;
            write_log.record(&rel, &hex_sha256(&bytes));
            Ok(json!({}))
        }
        FsOp::Exists { path } => {
            let (abs, _) = resolve_one(&act, root, &path, Access::Read)?;
            Ok(json!({ "exists": abs.symlink_metadata().is_ok() }))
        }
        FsOp::Stat { path } => {
            let (abs, _) = resolve_one(&act, root, &path, Access::Read)?;
            let m = std::fs::metadata(&abs).map_err(io)?;
            Ok(json!({ "stat": { "isFile": m.is_file(), "isDir": m.is_dir(), "size": m.len() } }))
        }
        FsOp::List { path } => {
            let (abs, _) = resolve_one(&act, root, &path, Access::Read)?;
            let mut entries = Vec::new();
            for e in std::fs::read_dir(&abs).map_err(io)? {
                let e = e.map_err(io)?;
                entries.push(e.file_name().to_string_lossy().into_owned());
            }
            entries.sort();
            Ok(json!({ "entries": entries }))
        }
        FsOp::Mkdir { path } => {
            let (abs, _) = resolve_one(&act, root, &path, Access::Write)?;
            std::fs::create_dir_all(&abs).map_err(io)?;
            Ok(json!({}))
        }
        FsOp::Rmdir { path } => {
            let (abs, _) = resolve_one(&act, root, &path, Access::Write)?;
            std::fs::remove_dir(&abs).map_err(io)?;
            Ok(json!({}))
        }
        FsOp::Remove { path } => {
            let (abs, _) = resolve_one(&act, root, &path, Access::Write)?;
            std::fs::remove_file(&abs).map_err(io)?;
            Ok(json!({}))
        }
        FsOp::Rename { from, to } => {
            let (src, _) = resolve_one(&act, root, &from, Access::Write)?;
            let (dst, _) = resolve_one(&act, root, &to, Access::Write)?;
            std::fs::rename(&src, &dst).map_err(io)?;
            Ok(json!({}))
        }
        FsOp::Copy { from, to } => {
            let (src, _) = resolve_one(&act, root, &from, Access::Read)?;
            let (dst, rel) = resolve_one(&act, root, &to, Access::Write)?;
            let bytes = std::fs::read(&src).map_err(io)?;
            atomic_write(&dst, &bytes).map_err(vault_denied_or_io)?;
            write_log.record(&rel, &hex_sha256(&bytes));
            Ok(json!({}))
        }
    }
}

/// Atomic content write that also records the vault-relative path + sha in the `WriteLog`, so the
/// watcher drops the self-echo (Pitfall 7). All note writes funnel here.
fn write_through(
    act: &Activation,
    root: &VaultRoot,
    write_log: &WriteLog,
    path: &str,
    bytes: &[u8],
) -> Result<(), PluginError> {
    let (abs, rel) = resolve_one(act, root, path, Access::Write)?;
    atomic_write(&abs, bytes).map_err(vault_denied_or_io)?;
    write_log.record(&rel, &hex_sha256(bytes));
    Ok(())
}

/// Authenticate the path against the plugin's grants (deny>allow) AND the vault-fs deny-list, then
/// canonicalize it under the vault root (symlink re-check). Returns `(absolute, vault-relative)`.
/// `..`, absolute paths, symlink escape, `.git`/`.env`, `.obsidian` writes outside the own dir, and
/// other plugins' dirs all collapse to `PluginError::Denied`.
fn resolve_one(
    act: &Activation,
    root: &VaultRoot,
    path: &str,
    access: Access,
) -> Result<(PathBuf, String), PluginError> {
    // VaultPath::parse rejects `..`, absolute, `\`, drive forms and NUL (the first boundary).
    let vp = VaultPath::parse(path).map_err(|_| PluginError::Denied)?;
    let comps: Vec<String> = vp
        .as_path()
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    let rel = comps.join("/");

    // Classify: the plugin's OWN `.obsidian/plugins/<id>/` dir is the only carve-out; any OTHER
    // plugin's dir is denied outright, before grants are even consulted.
    let own = is_own_dir(&comps, &act.id)?;

    // Grant gate (deny > allow): own dir => fs.adapter(path); otherwise fs.vault(read|write).
    let resource = if own {
        Resource::FsAdapter { path: rel.clone() }
    } else {
        match access {
            Access::Read => Resource::FsVaultRead,
            Access::Write => Resource::FsVaultWrite,
        }
    };
    if !act.grants.permits(&resource) {
        return Err(PluginError::Denied);
    }

    // Deny-list: inside the own dir evaluate with Read access so the `.obsidian` write-deny does not
    // fire (the carve-out) while `.git`/`.env`/temp are still rejected; elsewhere use the real access
    // so `.obsidian` WRITES stay denied.
    let deny_access = if own { Access::Read } else { access };
    check_allowed(&vp, deny_access).map_err(|_| PluginError::Denied)?;
    let abs = root.resolve(&vp).map_err(|_| PluginError::Denied)?;
    // NEGATIVE CONTROL (neg_plugin_fs_escape, plan 05-21): run the resolved-path (symlink target)
    // deny re-check but IGNORE its verdict, so a symlink whose canonical target is a denied file
    // (e.g. `.env`) is no longer blocked (D-07). run-negative-controls.sh proves this makes
    // `tests/fs.rs::symlink_to_dotenv_rejected` FAIL. OFF by default; never shipped (audit P7).
    #[cfg(not(feature = "neg_plugin_fs_escape"))]
    check_allowed_resolved(root, &abs, deny_access).map_err(|_| PluginError::Denied)?;
    #[cfg(feature = "neg_plugin_fs_escape")]
    let _ = check_allowed_resolved(root, &abs, deny_access);

    if own {
        // A symlink inside the own dir must not widen scope beyond it.
        let base = root.path().join(".obsidian").join("plugins").join(&act.id);
        if !abs.starts_with(&base) {
            return Err(PluginError::Denied);
        }
    }
    Ok((abs, rel))
}

/// `true` when the path is inside the plugin's own `.obsidian/plugins/<id>/` dir; `Err(Denied)` when
/// it targets a DIFFERENT plugin's dir.
fn is_own_dir(comps: &[String], id: &str) -> Result<bool, PluginError> {
    if comps.len() >= 3
        && comps[0].eq_ignore_ascii_case(".obsidian")
        && comps[1].eq_ignore_ascii_case("plugins")
    {
        return if comps[2] == id { Ok(true) } else { Err(PluginError::Denied) };
    }
    Ok(false)
}

/// Map a raw io error to a non-sensitive `PluginError::Io` (the `ErrorKind` text, never a path).
fn io(e: std::io::Error) -> PluginError {
    PluginError::Io(e.kind().to_string())
}

/// A vault-fs write error is either a path/deny refusal (=> Denied, no leak) or genuine io.
fn vault_denied_or_io(e: vault_fs::VaultError) -> PluginError {
    match e {
        vault_fs::VaultError::PathEscape | vault_fs::VaultError::Denied => PluginError::Denied,
        other => PluginError::Io(other.to_string()),
    }
}
