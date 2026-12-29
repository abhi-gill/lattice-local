//! Rust-driven signed updater (DIST-02/DIST-03). The webview can only invoke
//! `update_check` / `update_apply`; it never supplies a version or URL, and holds no
//! `updater:*` permission. `update_apply` performs its own fresh check and installs only
//! what that check returned. Downgrade defense: plugin >= 2.12 with `requireSignedVersion`,
//! the default newer-only comparator (we never set a custom one), and the downgrade-allow flag is never set.

use crate::error::AppError;
use crate::events::{self, UpdateProgress, UpdateState};
use serde::Serialize;
use std::future::Future;
use std::pin::Pin;
use tauri::AppHandle;
use tauri_plugin_updater::UpdaterExt;

pub type BoxFut<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

#[derive(Debug, Serialize)]
pub struct UpdateInfo {
    pub version: String,
    pub notes: Option<String>,
}

/// Result classification shared by the command path and the e2e self-test.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum UpdateOutcome {
    Updated,
    NoUpdate,
    Rejected,
    Error,
}

pub fn classify_update_error(msg: &str) -> UpdateOutcome {
    let m = msg.to_lowercase();
    if m.contains("signature")
        || m.contains("signed version")
        || m.contains("was signed for version")
        || m.contains("endpoint announced")
        || m.contains("requiresignedversion")
        || m.contains("signed-version")
        || m.contains("version mismatch")
        || m.contains("downgrade")
        || m.contains("not newer")
    {
        UpdateOutcome::Rejected
    } else if m.contains("no update") || m.contains("up to date") || m.contains("up-to-date") {
        UpdateOutcome::NoUpdate
    } else {
        UpdateOutcome::Error
    }
}

/// Strip URLs (which may embed credentials) and map known cases to clear messages.
pub fn sanitize_error(msg: &str) -> String {
    let lower = msg.to_lowercase();
    if lower.contains("permission denied") || lower.contains("read-only") || lower.contains("operation not permitted") {
        return "cannot replace the app in its current location; move Lattice to the Applications folder and try again".into();
    }
    msg.split_whitespace()
        .map(|w| if w.contains("://") { "<url>" } else { w })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A downloaded-able update, abstracted so tests need no network.
pub trait Installable: Send {
    fn version(&self) -> String;
    fn notes(&self) -> Option<String>;
    fn install<'a>(
        &'a self,
        on_chunk: &'a mut (dyn FnMut(u64, Option<u64>) + Send),
    ) -> BoxFut<'a, Result<(), String>>;
}

pub trait Checker: Send + Sync {
    fn check(&self) -> BoxFut<'_, Result<Option<Box<dyn Installable>>, String>>;
}

struct RealUpdate(tauri_plugin_updater::Update);

impl Installable for RealUpdate {
    fn version(&self) -> String {
        self.0.version.clone()
    }
    fn notes(&self) -> Option<String> {
        self.0.body.clone()
    }
    fn install<'a>(
        &'a self,
        on_chunk: &'a mut (dyn FnMut(u64, Option<u64>) + Send),
    ) -> BoxFut<'a, Result<(), String>> {
        Box::pin(async move {
            self.0
                .download_and_install(|c, t| on_chunk(c as u64, t), || {})
                .await
                .map_err(|e| e.to_string())
        })
    }
}

pub struct TauriChecker(pub AppHandle);

impl Checker for TauriChecker {
    fn check(&self) -> BoxFut<'_, Result<Option<Box<dyn Installable>>, String>> {
        Box::pin(async move {
            let updater = self.0.updater().map_err(|e| e.to_string())?;
            let found = updater.check().await.map_err(|e| e.to_string())?;
            Ok(found.map(|u| Box::new(RealUpdate(u)) as Box<dyn Installable>))
        })
    }
}

pub async fn check_with(checker: &dyn Checker) -> Result<Option<UpdateInfo>, AppError> {
    match checker.check().await {
        Ok(Some(u)) => Ok(Some(UpdateInfo { version: u.version(), notes: u.notes() })),
        Ok(None) => Ok(None),
        Err(e) => Err(AppError::Update(sanitize_error(&e))),
    }
}

/// Fresh check then install. Returns Ok(true) if an update was installed (caller restarts),
/// Ok(false) if there was nothing to install.
pub async fn apply_with(
    checker: &dyn Checker,
    mut on_progress: impl FnMut(UpdateProgress) + Send,
    mut on_state: impl FnMut(&str) + Send,
) -> Result<bool, AppError> {
    on_state("checking");
    let update = match checker.check().await {
        Ok(Some(u)) => u,
        Ok(None) => {
            on_state("up-to-date");
            return Ok(false);
        }
        Err(e) => {
            on_state("error");
            return Err(AppError::Update(sanitize_error(&e)));
        }
    };
    on_state("downloading");
    let mut cb = |chunk: u64, total: Option<u64>| on_progress(UpdateProgress { chunk, total });
    if let Err(e) = update.install(&mut cb).await {
        on_state("error");
        return Err(AppError::Update(sanitize_error(&e)));
    }
    on_state("installing");
    Ok(true)
}

/// Shared by `update_apply` and the e2e self-test. Does NOT restart.
pub async fn run_apply(app: &AppHandle) -> Result<bool, AppError> {
    let a1 = app.clone();
    let a2 = app.clone();
    apply_with(
        &TauriChecker(app.clone()),
        move |p| {
            let _ = events::emit_update_progress(&a1, p);
        },
        move |s| {
            let _ = events::emit_update_state(&a2, UpdateState { state: s.to_string() });
        },
    )
    .await
}

#[tauri::command]
pub async fn update_check(app: AppHandle) -> Result<Option<UpdateInfo>, AppError> {
    check_with(&TauriChecker(app)).await
}

#[tauri::command]
pub async fn update_apply(app: AppHandle) -> Result<(), AppError> {
    if run_apply(&app).await? {
        app.restart();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn classify_maps_messages() {
        assert_eq!(classify_update_error("the signature could not be verified"), UpdateOutcome::Rejected);
        assert_eq!(classify_update_error("signed version does not match manifest"), UpdateOutcome::Rejected);
        assert_eq!(
            classify_update_error("The update was signed for version 0.0.1 but the update endpoint announced version 9.9.9."),
            UpdateOutcome::Rejected
        );
        assert_eq!(classify_update_error("no update available"), UpdateOutcome::NoUpdate);
        assert_eq!(classify_update_error("connection reset"), UpdateOutcome::Error);
    }

    struct Failing;
    impl Checker for Failing {
        fn check(&self) -> BoxFut<'_, Result<Option<Box<dyn Installable>>, String>> {
            Box::pin(async { Err("error sending request for url (https://user:pw@127.0.0.1:1/latest.json)".to_string()) })
        }
    }

    #[test]
    fn check_error_is_string_without_url_credentials() {
        let r = tauri::async_runtime::block_on(check_with(&Failing));
        let msg = match r {
            Err(AppError::Update(m)) => m,
            other => panic!("expected Update error, got {other:?}"),
        };
        assert!(!msg.contains("pw"), "{msg}");
        assert!(!msg.contains("://"), "{msg}");
    }

    struct Empty;
    impl Checker for Empty {
        fn check(&self) -> BoxFut<'_, Result<Option<Box<dyn Installable>>, String>> {
            Box::pin(async { Ok(None) })
        }
    }

    #[test]
    fn apply_without_update_does_not_restart() {
        let restarted = AtomicBool::new(false);
        let r = tauri::async_runtime::block_on(apply_with(&Empty, |_| {}, |_| {}));
        // caller restarts only on Ok(true)
        if matches!(r, Ok(true)) {
            restarted.store(true, Ordering::SeqCst);
        }
        assert!(matches!(r, Ok(false)));
        assert!(!restarted.load(Ordering::SeqCst));
    }
}
