use redact::{install_panic_hook, Registry, RedactingMakeWriter};
use std::sync::{Arc, Mutex};

const CANARY: &str = "lat_canary_SECRET_123";

#[derive(Debug)]
#[allow(dead_code)]
struct Holder {
    token_field: String,
}

#[test]
fn canary() {
    let reg = Registry::new();
    reg.register(CANARY);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.log");
    let file = std::fs::File::create(&path).unwrap();
    let file = Arc::new(Mutex::new(file));
    let make = {
        let file = file.clone();
        move || FileSink(file.clone())
    };
    let writer = RedactingMakeWriter::new(make, reg.clone());
    let sub = tracing_subscriber::fmt().with_writer(writer).with_ansi(false).finish();

    tracing::subscriber::with_default(sub, || {
        install_panic_hook(reg.clone());
        tracing::info!("info {CANARY}");
        tracing::error!("error {CANARY}");
        let h = Holder { token_field: CANARY.to_string() };
        tracing::info!("debug {:?}", h);
        tracing::info!(field = CANARY, "structured");
        let _ = std::panic::catch_unwind(|| panic!("boom {CANARY}"));
        let _ = std::panic::take_hook();
    });

    let contents = std::fs::read_to_string(&path).unwrap();
    assert!(contents.contains("info"), "log was written: {contents}");
    assert!(contents.contains("panic"), "panic routed: {contents}");
    assert_eq!(contents.matches(CANARY).count(), 0, "{contents}");
}

struct FileSink(Arc<Mutex<std::fs::File>>);
impl std::io::Write for FileSink {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        std::io::Write::write(&mut *self.0.lock().unwrap(), b)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        std::io::Write::flush(&mut *self.0.lock().unwrap())
    }
}
