//! Plan 04-12: connect logs carry neither the credential nor the endpoint query.
//! Own test binary: a scoped tracing subscriber races with callsite interest caching when other
//! tests in the same process hit the same callsites without one.
#[path = "../crates/brain-client/tests/support/recording_server.rs"]
#[allow(dead_code)]
mod recording_server;

use brain_client::config::{AuthKind, LocalScope, NewBrain, Transport};
use lattice_lib::brain_state::BrainManager;
use lattice_lib::kv::KvStore;
use lattice_lib::state::SecretsState;
use recording_server::RecordingServer;
use secrets::MemoryStore;
use std::sync::{Arc, Mutex};
use tauri::test::{mock_builder, mock_context, noop_assets};

const FX: &str = "gbrain-capabilities";

#[derive(Clone, Default)]
struct Buf(Arc<Mutex<Vec<u8>>>);
impl std::io::Write for Buf {
    fn write(&mut self, d: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(d);
        Ok(d.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Buf {
    type Writer = Buf;
    fn make_writer(&'a self) -> Buf {
        self.clone()
    }
}

#[tokio::test(flavor = "current_thread")]
async fn logs_contain_neither_credential_nor_url_query() {
    let s = RecordingServer::start(FX).await;
    let dir = tempfile::tempdir().unwrap();
    let kv = KvStore::open(dir.path()).unwrap();
    let mgr = BrainManager::load(&kv, dir.path());
    let app = mock_builder().build(mock_context(noop_assets())).unwrap();
    let secrets = SecretsState::new(Arc::new(MemoryStore::new()), redact::Registry::new());
    let url = format!("{}?qcanary=URLQUERY_CANARY_77", s.url);
    let id = mgr
        .add(
            &kv,
            secrets.store.as_ref(),
            NewBrain {
                name: "a".into(),
                endpoint: url,
                transport: Transport::Http,
                auth: AuthKind::Bearer,
                scopes: vec![LocalScope::Read],
                oauth_scopes: vec![],
                preset_id: None,
                allow_private_network: true,
                stdio: None,
            },
        )
        .unwrap()
        .id;
    let opaque = "opaque-credential-value-for-log-scan";
    mgr.set_credential(&kv, &secrets, &id, opaque).unwrap();
    let buf = Buf::default();
    let sub = lattice_lib::logging::subscriber(redact::RedactingMakeWriter::new(buf.clone(), secrets.registry.clone()));
    let _g = tracing::subscriber::set_default(sub);
    mgr.connect(app.handle(), &secrets, &id).await.unwrap();
    mgr.test_connection(&secrets, &id).await.unwrap();
    s.set_down(true);
    mgr.connect(app.handle(), &secrets, &id).await.unwrap();
    let out = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
    assert!(!out.is_empty(), "something must be logged");
    assert!(!out.contains(opaque) && !out.contains("URLQUERY_CANARY") && !out.contains("qcanary"), "{out}");
}
