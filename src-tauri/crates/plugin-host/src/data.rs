//! Brokered plugin-data effects (`plugin_data`, 05-07): `loadData`/`saveData` against the plugin's
//! own `<vault>/.obsidian/plugins/<id>/data.json` ONLY (D-09). `.obsidian` is write-denied in
//! vault-fs, so this is a SEPARATE path-locked atomic writer — the path is derived from the token's
//! id (never from a request field, D-05).
//!
//! Rules (D-09, Pitfall 5):
//!   - **load** returns the current JSON (or `{}`) and NEVER writes — icon-folder/obsidian-git only
//!     persist on an explicit `saveData`, so a load that writes would clobber the owner's Obsidian.
//!   - **save** validates a size cap, writes atomically (temp + rename), and routes secret-shaped
//!     keys (`password`/`token`/`secret`/`localApiToken`, case-insensitive) to the OS keychain,
//!     replacing the on-disk value with a placeholder. Secret VALUES are never written to the file
//!     and never logged (redaction posture).

use crate::token::TokenTable;
use crate::PluginError;
use secrets::{SecretKey, SecretStore, SecretString};
use serde_json::{json, Map, Value};
use std::path::PathBuf;
use vault_fs::{atomic_write, VaultRoot};

/// Hard size cap for a plugin's `data.json` (D-09 size-capped; DoS guard, V8/resource-exhaustion).
const MAX_DATA_BYTES: usize = 1024 * 1024; // 1 MiB

/// What replaces a secret-shaped value on disk once the real value is in the keychain.
const KEYCHAIN_PLACEHOLDER: &str = "__lattice_keychain__";

/// Case-insensitive substrings that mark a key as secret-shaped (D-09, Pitfall 5).
const SECRET_PATTERNS: [&str; 4] = ["password", "token", "secret", "localapitoken"];

/// `plugin_data` broker entry. `root`/`secrets` are injected by the command layer (05-05's uniform
/// broker signature was extended here, plus the single delegating call line in `plugins.rs`).
pub fn handle(
    table: &TokenTable,
    token: &str,
    op: &Value,
    root: &VaultRoot,
    secrets: &dyn SecretStore,
) -> Result<Value, PluginError> {
    // Identity first (D-05): the id — and therefore the locked path — comes from the token, NOT a
    // request field. An unknown/revoked token denies.
    let act = table.by_token(token).ok_or(PluginError::Denied)?;
    let op: DataOp = serde_json::from_value(op.clone()).map_err(|_| PluginError::Invalid("op"))?;
    let path = data_path(root, &act.id);

    match op {
        DataOp::Get => Ok(json!({ "data": load(&path)? })),
        DataOp::Save { data } => {
            // Route secrets to the keychain BEFORE serializing, so no secret value ever hits the file.
            let redacted = route_secrets(data, &act.id, secrets)?;
            let bytes = serde_json::to_vec(&redacted).map_err(|_| PluginError::Invalid("encode"))?;
            if bytes.len() > MAX_DATA_BYTES {
                // Reject oversize BEFORE touching disk: nothing is written.
                return Err(PluginError::Invalid("data too large"));
            }
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| PluginError::Io(e.kind().to_string()))?;
            }
            atomic_write(&path, &bytes).map_err(|e| PluginError::Io(e.to_string()))?;
            // Echo back the redacted view (placeholders), never the raw secrets.
            Ok(json!({ "data": redacted }))
        }
    }
}

/// `data.json` locked under the plugin's own id (D-09). The only path this broker will ever touch.
fn data_path(root: &VaultRoot, id: &str) -> PathBuf {
    root.path().join(".obsidian").join("plugins").join(id).join("data.json")
}

/// Read the current `data.json`, or `{}` when absent. NEVER writes (D-09).
fn load(path: &PathBuf) -> Result<Value, PluginError> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| PluginError::Invalid("corrupt data.json")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(json!({})),
        Err(e) => Err(PluginError::Io(e.kind().to_string())),
    }
}

/// Recursively replace secret-shaped values with a placeholder, storing the real value in the
/// keychain keyed `plugin:<id>/<key>`. Nested objects/arrays are walked so a secret cannot hide one
/// level down.
fn route_secrets(val: Value, id: &str, secrets: &dyn SecretStore) -> Result<Value, PluginError> {
    match val {
        Value::Object(map) => {
            let mut out = Map::with_capacity(map.len());
            for (k, v) in map {
                if is_secret_key(&k) {
                    let secret = match &v {
                        Value::String(s) => s.clone(),
                        other => other.to_string(),
                    };
                    store_secret(secrets, id, &k, &secret)?;
                    out.insert(k, Value::String(KEYCHAIN_PLACEHOLDER.to_string()));
                } else {
                    out.insert(k, route_secrets(v, id, secrets)?);
                }
            }
            Ok(Value::Object(out))
        }
        Value::Array(arr) => {
            let mut out = Vec::with_capacity(arr.len());
            for v in arr {
                out.push(route_secrets(v, id, secrets)?);
            }
            Ok(Value::Array(out))
        }
        other => Ok(other),
    }
}

fn is_secret_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    SECRET_PATTERNS.iter().any(|p| lower.contains(p))
}

/// Store a secret value in the OS keychain. The value is never logged. `SecretKey` forbids `:` in a
/// component, so the plugin id + data key are joined with `/` under the `plugin` kind — the account
/// is `plugin:<id>/<key>`.
fn store_secret(secrets: &dyn SecretStore, id: &str, key: &str, value: &str) -> Result<(), PluginError> {
    let sk = SecretKey::new("plugin", &format!("{id}/{key}"))
        .map_err(|_| PluginError::Invalid("secret key"))?;
    secrets
        .set(&sk, SecretString::from(value.to_string()))
        .map_err(|_| PluginError::Io("keychain".to_string()))
}

/// Multiplexed data op. `Save` carries the full JSON document; there is deliberately NO path field —
/// the path is locked to the token's id (D-05/D-09).
#[derive(Debug, serde::Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
enum DataOp {
    Get,
    Save { data: Value },
}
