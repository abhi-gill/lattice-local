use crate::error::AppError;
use crate::state::SecretsState;
use secrets::{ExposeSecret, SecretError, SecretKey, SecretString};
use tauri::State;

// Write-only surface (D-07): the webview can set, probe, and delete, never read.
// There is deliberately NO getter command.

fn key(kind: &str, id: &str) -> Result<SecretKey, AppError> {
    SecretKey::new(kind, id).map_err(map_err)
}

/// Error text never includes the secret value.
fn map_err(e: SecretError) -> AppError {
    AppError::Keychain(e.to_string())
}

#[tauri::command]
pub fn secret_set(
    state: State<'_, SecretsState>,
    kind: String,
    id: String,
    value: String,
) -> Result<(), AppError> {
    let k = key(&kind, &id)?;
    // Register first so even a failing store call cannot leak the value to logs.
    state.registry.register(&value);
    let secret = SecretString::from(value);
    state.store.set(&k, secret).map_err(map_err)
}

#[tauri::command]
pub fn secret_exists(
    state: State<'_, SecretsState>,
    kind: String,
    id: String,
) -> Result<bool, AppError> {
    state.store.exists(&key(&kind, &id)?).map_err(map_err)
}

#[tauri::command]
pub fn secret_delete(
    state: State<'_, SecretsState>,
    kind: String,
    id: String,
) -> Result<(), AppError> {
    let k = key(&kind, &id)?;
    if let Ok(Some(v)) = state.store.get(&k) {
        state.registry.unregister(v.expose_secret());
    }
    state.store.delete(&k).map_err(map_err)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::SecretsState;
    use redact::Registry;
    use secrets::MemoryStore;
    use std::sync::Arc;
    use tauri::test::{get_ipc_response, mock_builder, mock_context, noop_assets, INVOKE_KEY};
    use tauri::webview::InvokeRequest;
    use tauri::{ipc::CallbackFn, ipc::InvokeBody, WebviewWindowBuilder};

    fn app(reg: Registry) -> tauri::App<tauri::test::MockRuntime> {
        mock_builder()
            .manage(SecretsState::new(Arc::new(MemoryStore::new()), reg))
            .invoke_handler(tauri::generate_handler![secret_set, secret_exists, secret_delete])
            .build(mock_context(noop_assets()))
            .unwrap()
    }

    fn call(
        wv: &tauri::WebviewWindow<tauri::test::MockRuntime>,
        cmd: &str,
        body: serde_json::Value,
    ) -> Result<serde_json::Value, serde_json::Value> {
        get_ipc_response(
            wv,
            InvokeRequest {
                cmd: cmd.into(),
                callback: CallbackFn(0),
                error: CallbackFn(1),
                url: "tauri://localhost".parse().unwrap(),
                body: InvokeBody::Json(body),
                headers: Default::default(),
                invoke_key: INVOKE_KEY.to_string(),
            },
        )
        .map(|b| b.deserialize::<serde_json::Value>().unwrap())
    }

    const V: &str = "lat_cmd_SECRET_456";

    #[test]
    fn secret_set_exists_delete_never_echo_value() {
        let a = app(Registry::new());
        let wv = WebviewWindowBuilder::new(&a, "main", Default::default()).build().unwrap();
        let b = serde_json::json!({"kind":"sync","id":"b1","value":V});
        let idb = serde_json::json!({"kind":"sync","id":"b1"});
        let r1 = call(&wv, "secret_set", b).unwrap();
        let r2 = call(&wv, "secret_exists", idb.clone()).unwrap();
        assert_eq!(r2, serde_json::json!(true));
        let r3 = call(&wv, "secret_delete", idb.clone()).unwrap();
        let r4 = call(&wv, "secret_exists", idb).unwrap();
        assert_eq!(r4, serde_json::json!(false));
        for r in [r1, r2, r3, r4] {
            assert!(!r.to_string().contains(V));
        }
    }

    #[test]
    fn logged_secret_is_redacted_in_log_file() {
        let reg = Registry::new();
        let a = app(reg.clone());
        let wv = WebviewWindowBuilder::new(&a, "main", Default::default()).build().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let (d, guard) = crate::logging::dispatch(dir.path(), reg, false);
        call(&wv, "secret_set", serde_json::json!({"kind":"k","id":"i","value":V})).unwrap();
        tracing::dispatcher::with_default(&d, || tracing::error!("failed using {V}"));
        drop(d);
        drop(guard);
        let mut all = String::new();
        for e in std::fs::read_dir(dir.path()).unwrap() {
            all += &std::fs::read_to_string(e.unwrap().path()).unwrap();
        }
        assert!(all.contains("[REDACTED]"), "{all}");
        assert!(!all.contains(V), "{all}");
    }

    #[test]
    fn invalid_key_errors_without_echoing_value() {
        let a = app(Registry::new());
        let wv = WebviewWindowBuilder::new(&a, "main", Default::default()).build().unwrap();
        let err = call(&wv, "secret_set", serde_json::json!({"kind":"","id":"","value":V}))
            .unwrap_err();
        let s = err.to_string();
        assert!(s.contains("keychain"), "{s}");
        assert!(!s.contains(V));
    }

    #[test]
    fn no_secret_getter_command_exists() {
        let list = include_str!("../../commands.list");
        let lib = include_str!("../lib.rs");
        for n in list.lines().map(str::trim).filter(|l| !l.is_empty()) {
            assert!(
                !["secret_get", "get_secret", "token", "secret_read", "secret_value"]
                    .iter()
                    .any(|bad| n.contains(bad)),
                "forbidden command {n}"
            );
        }
        assert!(!lib.contains("secrets::secret_get"));
    }
}
