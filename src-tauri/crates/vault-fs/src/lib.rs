//! Vault filesystem primitives: scoped paths, verbatim read, atomic verbatim write.
//! Lossless invariant (D-06): note text is never decoded lossily, normalized, or re-serialized.
#![forbid(unsafe_code)]

mod deny;
mod list;
mod ops;
mod path;
mod read;
mod tree;
mod write;
mod write_log;

pub use deny::{check_allowed, check_allowed_resolved, Access};
pub use ops::{create_dir, create_note, rename_entry, trash_entry, DirTrasher, OsTrasher, Trasher};
pub use tree::{tree, TreeEntry};
pub use write_log::WriteLog;
pub use list::{list, sweep_temp_files, EntryKind, VaultEntry};
pub use path::{VaultPath, VaultRoot};
pub use read::{detect_eol, hex_sha256, read_note, Eol, NoteRead};
pub use write::{atomic_write, write_note_verbatim, WriteResult, TEMP_PREFIX};

#[derive(Debug, thiserror::Error)]
pub enum VaultError {
    #[error("path escapes vault")]
    PathEscape,
    #[error("file changed on disk since it was read")]
    Conflict { current_hash: String },
    #[error("not valid UTF-8 text")]
    NotText,
    #[error("path is not accessible")]
    Denied,
    #[error("target already exists")]
    Exists,
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
}
