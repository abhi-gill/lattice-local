use crate::{check_allowed, check_allowed_resolved, Access, VaultError, VaultPath, VaultRoot};
use serde::Serialize;
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Eol {
    Lf,
    Crlf,
    Cr,
    Mixed,
}

#[derive(Debug)]
pub struct NoteRead {
    pub text: String,
    pub sha256: String,
    pub eol: Eol,
    pub bom: bool,
    pub final_newline: bool,
}

pub fn hex_sha256(bytes: &[u8]) -> String {
    let d = Sha256::digest(bytes);
    d.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn detect_eol(bytes: &[u8]) -> Eol {
    let (mut crlf, mut cr, mut lf) = (0usize, 0usize, 0usize);
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\r' if bytes.get(i + 1) == Some(&b'\n') => {
                crlf += 1;
                i += 1;
            }
            b'\r' => cr += 1,
            b'\n' => lf += 1,
            _ => {}
        }
        i += 1;
    }
    match (crlf > 0, cr > 0, lf > 0) {
        (false, false, _) => Eol::Lf,
        (true, false, false) => Eol::Crlf,
        (false, true, false) => Eol::Cr,
        _ => Eol::Mixed,
    }
}

pub fn read_note(root: &VaultRoot, rel: &VaultPath) -> Result<NoteRead, VaultError> {
    check_allowed(rel, Access::Read)?;
    let abs = root.resolve(rel)?;
    check_allowed_resolved(root, &abs, Access::Read)?;
    let bytes = std::fs::read(&abs)?;
    let sha256 = hex_sha256(&bytes);
    let eol = detect_eol(&bytes);
    let bom = bytes.starts_with(&[0xEF, 0xBB, 0xBF]);
    let final_newline = bytes.last() == Some(&b'\n');
    let text = String::from_utf8(bytes).map_err(|_| VaultError::NotText)?;
    Ok(NoteRead { text, sha256, eol, bom, final_newline })
}
