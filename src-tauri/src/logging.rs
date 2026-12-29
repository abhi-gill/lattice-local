//! Logging init. All output goes through the redacting writer; there is no
//! webview/console log target and no Tauri log plugin.

use redact::{RedactingMakeWriter, Registry};
use std::path::Path;
use tracing::{Dispatch, Level};
use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::filter::{LevelFilter, Targets};
use tracing_subscriber::fmt::writer::MakeWriterExt;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::Layer;

/// Target directives: application at INFO, MCP / HTTP / TLS stacks capped at WARN so request
/// and header detail can never reach the log (defense in depth next to the redacting writer).
pub const NOISY_TARGETS: [&str; 6] = ["rmcp", "reqwest", "hyper", "hyper_util", "h2", "rustls"];

pub fn filter() -> Targets {
    NOISY_TARGETS
        .iter()
        .fold(Targets::new().with_default(LevelFilter::INFO), |t, name| t.with_target(*name, Level::WARN))
}

/// Subscriber with the standard filter writing through `make_writer`.
pub fn subscriber<W>(make_writer: W) -> impl tracing::Subscriber + Send + Sync
where
    W: for<'a> tracing_subscriber::fmt::MakeWriter<'a> + Send + Sync + 'static,
{
    tracing_subscriber::registry().with(tracing_subscriber::fmt::layer().with_writer(make_writer).with_ansi(false).with_filter(filter()))
}

/// Build a redacting subscriber writing to a rolling file in `dir`
/// (and stderr in debug builds). The guard must be kept alive to flush.
pub fn dispatch(dir: &Path, registry: Registry, also_stderr: bool) -> (Dispatch, WorkerGuard) {
    let appender = tracing_appender::rolling::daily(dir, "lattice.log");
    let (nb, guard) = tracing_appender::non_blocking(appender);
    let d = if also_stderr {
        let w = RedactingMakeWriter::new(nb.and(std::io::stderr), registry);
        Dispatch::new(subscriber(w))
    } else {
        let w = RedactingMakeWriter::new(nb, registry);
        Dispatch::new(subscriber(w))
    };
    (d, guard)
}

/// Install globally and install the scrubbing panic hook.
pub fn init(dir: &Path, registry: Registry) -> Option<WorkerGuard> {
    let _ = std::fs::create_dir_all(dir);
    let (d, guard) = dispatch(dir, registry.clone(), cfg!(debug_assertions));
    if tracing::dispatcher::set_global_default(d).is_err() {
        return None;
    }
    redact::install_panic_hook(registry);
    Some(guard)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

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

    #[test]
    fn mcp_http_tls_targets_capped_at_warn() {
        let buf = Buf::default();
        let d = Dispatch::new(subscriber(buf.clone()));
        tracing::dispatcher::with_default(&d, || {
            tracing::debug!(target: "rmcp", "rmcp-debug");
            tracing::info!(target: "reqwest", "reqwest-info");
            tracing::info!(target: "hyper", "hyper-info");
            tracing::info!(target: "hyper_util::client", "hyper-util-info");
            tracing::info!(target: "h2::codec", "h2-info");
            tracing::info!(target: "rustls::client", "rustls-info");
            tracing::warn!(target: "reqwest", "reqwest-warn");
            tracing::info!("app-info");
        });
        let out = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
        for quiet in ["rmcp-debug", "reqwest-info", "hyper-info", "hyper-util-info", "h2-info", "rustls-info"] {
            assert!(!out.contains(quiet), "{quiet} leaked: {out}");
        }
        assert!(out.contains("reqwest-warn") && out.contains("app-info"), "{out}");
    }
}
