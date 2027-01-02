//! Embedded PTY session manager for local Herdr agents.
//!
//! Spawns ONLY validated `HERDR_SESSION=<session> <herdr_bin> agent attach <agent>` commands via
//! `portable-pty` — never a shell (`sh -c`) and never an arbitrary command string from the webview.
//! Output bytes are streamed to the webview as base64-encoded `terminal-data` Tauri events so
//! arbitrary escape sequences and split multibyte UTF-8 sequences cross IPC losslessly.

use crate::error::AppError;
use portable_pty::{native_pty_system, ChildKiller, CommandBuilder, MasterPty, PtySize};
use serde::Serialize;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter};

pub(crate) const EVENT_DATA: &str = "terminal-data";
pub(crate) const EVENT_EXIT: &str = "terminal-exit";

const COLS_MIN: u16 = 20;
const COLS_MAX: u16 = 500;
const ROWS_MIN: u16 = 5;
const ROWS_MAX: u16 = 200;
const READ_BUF_BYTES: usize = 8192;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalDataPayload {
    pub id: String,
    /// Base64-encoded raw PTY output bytes.
    pub data: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalExitPayload {
    pub id: String,
    pub code: Option<u32>,
}

struct PtySession {
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    killer: Box<dyn ChildKiller + Send + Sync>,
}

impl Drop for PtySession {
    fn drop(&mut self) {
        let _ = self.killer.kill();
    }
}

/// Managed Tauri state holding live embedded agent PTY sessions.
#[derive(Clone, Default)]
pub struct TerminalManager {
    inner: Arc<Mutex<HashMap<String, PtySession>>>,
    next_id: Arc<AtomicU64>,
}

impl TerminalManager {
    fn clamp_size(cols: u16, rows: u16) -> PtySize {
        PtySize {
            rows: rows.clamp(ROWS_MIN, ROWS_MAX),
            cols: cols.clamp(COLS_MIN, COLS_MAX),
            pixel_width: 0,
            pixel_height: 0,
        }
    }

    pub fn open_agent(
        &self,
        app: AppHandle,
        session: &str,
        agent: &str,
        herdr_bin: &str,
        cols: u16,
        rows: u16,
    ) -> Result<String, AppError> {
        if !super::local::valid_session(session) || !super::valid_name(agent) {
            return Err(AppError::Invalid("fleet/agent name"));
        }
        if !super::local::safe_bin_path(herdr_bin) {
            return Err(AppError::Invalid("herdr binary path"));
        }

        let pty_system = native_pty_system();
        let size = Self::clamp_size(cols, rows);
        let pair = pty_system
            .openpty(size)
            .map_err(|e| AppError::Io(std::io::Error::other(format!("openpty: {e}"))))?;

        let mut cmd = CommandBuilder::new(herdr_bin);
        cmd.arg("agent");
        cmd.arg("attach");
        cmd.arg(agent);
        cmd.env("HERDR_SESSION", session);
        if std::env::var_os("TERM").is_none() {
            cmd.env("TERM", "xterm-256color");
        }
        cmd.env("COLORTERM", "truecolor");

        let mut child = pair
            .slave
            .spawn_command(cmd)
            .map_err(|e| AppError::Io(std::io::Error::other(format!("spawn herdr: {e}"))))?;
        // Drop slave immediately in parent so EOF propagates cleanly when the child exits.
        drop(pair.slave);

        let killer = child.clone_killer();
        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|e| AppError::Io(std::io::Error::other(format!("pty reader: {e}"))))?;
        let writer = pair
            .master
            .take_writer()
            .map_err(|e| AppError::Io(std::io::Error::other(format!("pty writer: {e}"))))?;

        let id = format!("term-{}", self.next_id.fetch_add(1, Ordering::Relaxed) + 1);
        self.inner.lock().unwrap().insert(
            id.clone(),
            PtySession {
                master: pair.master,
                writer,
                killer,
            },
        );

        let inner = self.inner.clone();
        let read_id = id.clone();
        std::thread::Builder::new()
            .name(format!("lattice-pty-{read_id}"))
            .spawn(move || {
                let mut buf = [0u8; READ_BUF_BYTES];
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            let data = encode_base64(&buf[..n]);
                            let _ = app.emit(
                                EVENT_DATA,
                                TerminalDataPayload {
                                    id: read_id.clone(),
                                    data,
                                },
                            );
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(_) => break,
                    }
                }
                let code = child.wait().ok().map(|s| s.exit_code());
                inner.lock().unwrap().remove(&read_id);
                let _ = app.emit(
                    EVENT_EXIT,
                    TerminalExitPayload {
                        id: read_id,
                        code,
                    },
                );
            })
            .map_err(AppError::Io)?;

        Ok(id)
    }

    pub fn write(&self, id: &str, data: &str) -> Result<(), AppError> {
        let mut map = self.inner.lock().unwrap();
        let session = map
            .get_mut(id)
            .ok_or(AppError::Invalid("unknown terminal session"))?;
        session.writer.write_all(data.as_bytes()).map_err(AppError::Io)?;
        session.writer.flush().map_err(AppError::Io)
    }

    pub fn resize(&self, id: &str, cols: u16, rows: u16) -> Result<(), AppError> {
        let map = self.inner.lock().unwrap();
        let session = map
            .get(id)
            .ok_or(AppError::Invalid("unknown terminal session"))?;
        let size = Self::clamp_size(cols, rows);
        session
            .master
            .resize(size)
            .map_err(|e| AppError::Io(std::io::Error::other(format!("pty resize: {e}"))))
    }

    pub fn close(&self, id: &str) -> Result<(), AppError> {
        if let Some(session) = self.inner.lock().unwrap().remove(id) {
            drop(session);
        }
        Ok(())
    }
}

/// Minimal RFC 4648 base64 encoder to avoid pulling an extra crate for PTY byte framing.
pub(crate) fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_base64_matches_rfc4648_vectors() {
        assert_eq!(encode_base64(b""), "");
        assert_eq!(encode_base64(b"f"), "Zg==");
        assert_eq!(encode_base64(b"fo"), "Zm8=");
        assert_eq!(encode_base64(b"foo"), "Zm9v");
        assert_eq!(encode_base64(b"foob"), "Zm9vYg==");
        assert_eq!(encode_base64(b"fooba"), "Zm9vYmE=");
        assert_eq!(encode_base64(b"foobar"), "Zm9vYmFy");
        assert_eq!(encode_base64(b"\x1b[32mok\x1b[0m"), "G1szMm1vaxtbMG0=");
    }

    #[test]
    fn clamp_size_bounds_dimensions() {
        let s = TerminalManager::clamp_size(0, 0);
        assert_eq!(s.cols, COLS_MIN);
        assert_eq!(s.rows, ROWS_MIN);
        let big = TerminalManager::clamp_size(9999, 9999);
        assert_eq!(big.cols, COLS_MAX);
        assert_eq!(big.rows, ROWS_MAX);
    }

    #[test]
    fn write_and_resize_reject_unknown_session() {
        let mgr = TerminalManager::default();
        assert!(mgr.write("term-999", "hi").is_err());
        assert!(mgr.resize("term-999", 80, 24).is_err());
        assert!(mgr.close("term-999").is_ok());
    }
}
