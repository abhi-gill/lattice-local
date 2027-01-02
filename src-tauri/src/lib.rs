pub mod alerts;
pub mod auth_state;
pub mod bookmarks;
pub mod brain_state;
pub mod collector;
pub mod commands;
pub mod dock_icon;
pub mod error;
mod events;
pub mod history_state;
pub mod index_state;
pub mod kv;
pub mod logging;
pub mod plugin_state;
pub mod plugins;
pub mod search_state;
#[cfg(feature = "e2e")]
mod selftest;
pub mod state;
pub mod sync_state;
pub mod watcher;

use commands::{app, auth, brain, external, history, index, search, secrets, sync, update, vault};

pub fn run() {
    // reqwest is built without a bundled TLS provider; install ring before any client is built.
    brain_client::netpolicy::ensure_ring_provider();
    let runtime_mode = app::RuntimeMode::from_env_and_args();
    let registry = redact::Registry::new();
    let builder = tauri::Builder::default();
    // Updater is Rust-driven only: no JS plugin, no updater:* permission, default comparator.
    #[cfg(desktop)]
    let builder = builder.plugin(tauri_plugin_updater::Builder::new().build());
    // Top-level navigation guard (Assumption A3, D-01, plan 05-04). Tauri 2 applies NO navigation
    // allowlist by default, so a top-level navigation / `window.open` to an external origin would
    // otherwise load in the webview — a channel `form-action 'none'` does not cover. This
    // plugin-level `on_navigation` cancels any navigation whose origin is not the app's own
    // (`tauri://`, `ipc:`, or the dev/Windows `*.localhost` forms). 05-21 asserts this.
    let builder = builder.plugin(
        tauri::plugin::Builder::<_, ()>::new("lattice-nav-guard")
            .on_navigation(|_webview, url| match url.scheme() {
                "tauri" | "ipc" => true,
                "http" | "https" => matches!(
                    url.host_str(),
                    Some("localhost") | Some("tauri.localhost") | Some("ipc.localhost")
                ),
                _ => false,
            })
            .build(),
    );
    // S1 spike (05-01): register the hash-pinned `lattice-plugin` custom URI scheme + the selftest
    // host scheme. CI-only (`--features e2e`); never in a release build (D-02, D-03).
    #[cfg(feature = "e2e")]
    let builder = crate::plugins::scheme::e2e::register(builder);
    // Production (05-05): the real `lattice-plugin` loader serves manifest-verified curated bytes
    // (D-02/D-12). Mutually exclusive with the e2e spike handler above.
    #[cfg(not(feature = "e2e"))]
    let builder = crate::plugins::scheme::register(builder);
    builder
        // Rust-side only; no capability grants dialog:* to the webview.
        .plugin(tauri_plugin_dialog::init())
        .manage(runtime_mode)
        .manage(external::OpenerState::default())
        .manage(commands::fleet::FleetBridge::default())
        .manage(commands::fleet::terminal::TerminalManager::default())
        .manage(state::VaultState::default())
        .manage(state::WriteLogState::default())
        .manage(state::WatcherState::default())
        .manage(index_state::IndexState::default())
        .manage(search_state::SearchState::default())
        .manage(history_state::HistoryState::default())
        .manage(state::TrashState(std::sync::Arc::new(vault_fs::OsTrasher)))
        .manage(state::SecretsState::from_env(registry.clone()))
        // Plugin host (05-05): the per-activation token table + redaction registry so minted tokens
        // are scrubbed from logs (D-05). Grants/flags persist via the app-data KV (D-06).
        .manage(plugin_state::PluginHost::new(registry.clone()))
        .setup(move |app| {
            use tauri::Manager;
            let data_dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
            // The event collector (LCC-19): records fleet, agent and brain changes while Lattice runs.
            let collector = std::sync::Arc::new(collector::EventCollector::start(
                &data_dir,
                env!("CARGO_PKG_VERSION"),
            ));
            app.state::<commands::fleet::FleetBridge>()
                .set_collector(Some(collector.clone()));
            app.manage(collector);
            app.manage(crate::bookmarks::BookmarksStore::new(data_dir.clone()));
            // Best effort: a history DB that cannot open leaves history disabled, never blocks saving.
            let hist = app.state::<history_state::HistoryState>();
            hist.open_in(&data_dir);
            hist.start_sweeper(history_state::SWEEP_INTERVAL);
            let kv = crate::kv::KvStore::open(data_dir.clone()).map_err(|e| e.to_string())?;
            // Phase 3 (03-16): the sync + auth managed state. W4 register-once — this is the ONLY
            // lib.rs change (two `.manage(...)` calls); the generate_handler! block + the ACL files
            // (commands.list, capabilities, dist-isolation) stay frozen from 03-04.
            app.manage(crate::sync_state::SyncManager::load(&kv, data_dir.clone()));
            app.manage(crate::auth_state::AuthManager::load(&kv, data_dir.clone()));
            // The Brains dashboard (LCC-30, A1): the control-center URLs in a private file, the password in the keychain.
            {
                let secrets = app.state::<state::SecretsState>();
                let settings = std::sync::Arc::new(cc_session::FileSettings::open(&data_dir));
                app.manage(cc_session::DashboardService::new(
                    data_dir.clone(),
                    settings,
                    secrets.store.clone(),
                ));
            }
            app.manage(brain_state::BrainManager::load(&kv, data_dir));
            // Queued writes left over from the last run resume (per brain) without a user action.
            // In local-only mode, don't auto-connect queued remote brains in the background.
            if !runtime_mode.local_only {
                app.state::<brain_state::BrainManager>()
                    .start_workers(app.handle());
            } else if let Some(w) = app.get_webview_window("main") {
                let _ = w.set_title("Lattice (Local Only)");
            }
            app.manage(brain_state::BrainConfirmer(std::sync::Arc::new(
                brain_state::NativeConfirmer(app.handle().clone()),
            )));
            // Native confirmation for plugin grant elevation (D-06); 05-06 drives it from
            // plugin_grants_set. Managed here so the webview never gets a dialog permission.
            app.manage(crate::plugin_state::PluginConfirmer(std::sync::Arc::new(
                crate::plugin_state::NativePluginConfirmer(app.handle().clone()),
            )));
            // Block-agent alerts (LCC-14): config from secret-free KV, token from keychain at send time.
            {
                let secrets = app.state::<state::SecretsState>();
                let engine =
                    alerts::AlertEngine::start(&kv, secrets.store.clone(), registry.clone());
                app.state::<commands::fleet::FleetBridge>()
                    .set_alerts(engine);
            }
            app.manage(kv);
            if let Ok(dir) = app.path().app_log_dir() {
                let guard = logging::init(&dir, registry.clone());
                *app.state::<state::SecretsState>().log_guard.lock().unwrap() = guard;
            }
            // CI-only: headless update self-test (never compiled into release builds).
            dock_icon::start(app.handle());
            #[cfg(feature = "e2e")]
            app.manage(crate::plugins::scheme::e2e::SelftestChannel::default());
            #[cfg(feature = "e2e")]
            selftest::maybe_run(app.handle());
            // The refresher otherwise starts when the Fleets or Brains view first asks for the cache, and the collector
            // (and the heartbeat that proves coverage) only gets data from it. Start it with the app when this run records,
            // last in setup so any setting applied above is in place before its first read (LCC-19 second read, finding 1).
            if app.state::<std::sync::Arc<collector::EventCollector>>().recording() {
                app.state::<commands::fleet::FleetBridge>().ensure_started();
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            app::app_info,
            vault::vault_open_dialog,
            vault::vault_list,
            vault::vault_read,
            vault::vault_write,
            vault::vault_tree,
            vault::vault_create,
            vault::vault_mkdir,
            vault::vault_rename,
            vault::vault_trash,
            vault::vault_info,
            vault::vault_reopen_last,
            commands::kv::app_state_get,
            commands::kv::app_state_set,
            commands::bookmarks::bookmarks_load,
            commands::bookmarks::bookmarks_save,
            secrets::secret_set,
            secrets::secret_exists,
            secrets::secret_delete,
            update::update_check,
            update::update_apply,
            index::index_snapshot,
            external::open_external,
            commands::fleet::fleet_cached,
            commands::fleet::fleet_refresh_now,
            commands::fleet::herd_agent_view,
            commands::fleet::herd_agent_explain,
            commands::fleet::herd_open_in_warp,
            commands::fleet::fleet_open_in_warp,
            commands::fleet::herd_terminal_open,
            commands::fleet::herd_terminal_write,
            commands::fleet::herd_terminal_resize,
            commands::fleet::herd_terminal_close,
            commands::fleet::local_herd_config_get,
            commands::fleet::local_herd_config_set,
            commands::fleet::local_herd_config_sync,
            commands::fleet::local_herd_create,
            commands::fleet::local_herd_action,
            commands::fleet::local_herd_inbox_read,
            commands::fleet::local_herd_inbox_set,
            commands::fleet::local_herd_brain_set,
            commands::event_log::events_week,
            commands::notifications::notifications_get,
            commands::notifications::notifications_server_set,
            commands::notifications::notifications_channel_set,
            commands::notifications::notifications_test,
            commands::notifications::notifications_simulate_blocked,
            commands::notifications::notifier_status,
            commands::notifications::notifier_config_write,
            commands::dashboard::dashboard_status,
            commands::dashboard::dashboard_url_set,
            commands::dashboard::dashboard_password_set,
            commands::dashboard::dashboard_password_clear,
            commands::dashboard::dashboard_get,
            commands::dashboard::dashboard_refresh,
            commands::dashboard::dashboard_history,
            commands::dashboard::dashboard_list,
            search::search_vault,
            search::search_cancel,
            history::history_list,
            history::history_read,
            history::history_snapshot,
            brain::brain_preset_list,
            brain::brain_list,
            brain::brain_add,
            brain::brain_update,
            brain::brain_remove,
            brain::brain_set_credential,
            brain::brain_clear_credential,
            brain::brain_connect,
            brain::brain_disconnect,
            brain::brain_test_connection,
            brain::brain_capabilities,
            brain::brain_slot_set,
            brain::brain_search,
            brain::brain_search_cancel,
            brain::brain_recall,
            brain::brain_pages_list,
            brain::brain_page_get,
            brain::brain_skills_list,
            brain::brain_skill_get,
            brain::brain_remember,
            brain::brain_queue_list,
            brain::brain_queue_retry,
            brain::brain_queue_discard,
            brain::brain_oauth_begin,
            brain::brain_oauth_cancel,
            brain::brain_read,
            brain::brain_public_info,
            commands::plugins::plugin_list,
            commands::plugins::plugin_install,
            commands::plugins::plugin_activate,
            commands::plugins::plugin_deactivate,
            commands::plugins::plugin_grants_get,
            commands::plugins::plugin_grants_set,
            commands::plugins::plugin_fs,
            commands::plugins::plugin_data,
            commands::plugins::plugin_exec,
            commands::plugins::plugin_http,
            sync::sync_status,
            sync::sync_provider_list,
            sync::sync_provider_set,
            sync::sync_provider_remove,
            sync::sync_start,
            sync::sync_pause,
            sync::sync_now,
            sync::sync_conflicts_list,
            sync::sync_e2e_enable,
            sync::sync_e2e_status,
            sync::sync_recover,
            sync::sync_device_enroll,
            auth::auth_status,
            auth::auth_account_create,
            auth::auth_account_login,
            auth::auth_logout,
            auth::auth_preset_list,
            auth::auth_provider_set,
            auth::auth_provider_remove,
            auth::auth_oauth_begin,
            auth::auth_oauth_cancel,
        ])
        .build(tauri::generate_context!())
        .expect("error while building Lattice")
        .run(|app, event| {
            // A clean `collector.stop` on quit (LCC-19), so the coverage line ends the run where it really ended.
            if let tauri::RunEvent::Exit = event {
                use tauri::Manager;
                if let Some(c) = app.try_state::<std::sync::Arc<collector::EventCollector>>() {
                    c.stop();
                }
            }
        });
}
