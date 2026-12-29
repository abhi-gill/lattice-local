//! Windows Credential Manager cap chunking (AUTH-04, D-13, 03-RESEARCH Pitfall 1).
//!
//! Windows' `CRED_MAX_CREDENTIAL_BLOB_SIZE` is `5 * 512 = 2560` bytes (~1,280 UTF-16 chars). A token
//! bundle larger than that fails to store in a single keychain entry. This layer splits a large
//! secret across numbered sibling entries (`<account>#0`, `<account>#1`, …) plus a header at the base
//! account, and reassembles them on read, keeping everything in the OS keychain (NEVER a file — the
//! wrapping-key alternative was rejected, D-13). It retrofits Phase-4 brain tokens too.
//!
//! SPEC-FIRST (03-05, D-17): the `tests/chunk.rs` RED suite pins this exact `set`/`get`/`delete`
//! signature + the `<account>#<n>` part-key scheme; 03-06 fills the bodies. Each chunk's value is
//! registered with the process-global redactor ([`crate::set_redactor`]) on set/get so a partial
//! write cannot leak to logs.
//!
//! Keychain-only (D-13): there is NO file I/O in this module. The off-by-default `neg_token_to_disk`
//! negative control deliberately leaks a token to disk via `crate::neg` (a separate file) so the
//! grep gate on this file stays clean and 03-18's keychain-only audit still trips when enabled.

use crate::{redact_value, Result, SecretError, SecretKey, SecretStore, SecretString};
use secrecy::ExposeSecret;

/// Windows Credential Manager per-entry blob cap. Values longer than this cannot live in a single
/// entry; the chunking layer keeps every stored entry at or under it (03-RESEARCH Pitfall 1). This is
/// the raw cap the mac `CappedStore` fixture simulates.
pub const MAX_CHUNK_BYTES: usize = 2560;

/// Conservative per-chunk payload size, well below [`MAX_CHUNK_BYTES`]. Windows stores credential
/// blobs as UTF-16, so ASCII roughly doubles in size on the wire; staying under ~half the raw cap
/// (with headroom) keeps each stored entry inside the real Windows limit, not just the mac fixture's
/// byte-length check. A >2560-byte secret therefore always splits into at least two chunks.
pub const CHUNK_MAX: usize = 1200;

/// Marks the base-account entry as a chunk header (vs a legacy single-entry secret). Uses control
/// chars that will not appear at the start of a real token, so legacy entries are detected and read
/// verbatim (back-compat with Phase-4 tokens).
const HEADER_MAGIC: &str = "\u{1}latchunk\u{1}";

/// Store `value` under `key`, splitting it into `<account>#0..n` sibling entries (each ≤ [`CHUNK_MAX`]
/// bytes) and a header at the base account. Chunks are written first and the header last, so a torn
/// write is detected on read (missing header/chunk or checksum mismatch) and yields `None` rather than
/// a partial secret (T-03-06-2). Every stored value is registered with the redactor (T-03-06-1).
///
/// Rejects a key whose id already contains the `#` separator (collision with the numbered scheme).
pub fn set(store: &dyn SecretStore, key: &SecretKey, value: SecretString) -> Result<()> {
    if key.id_has_separator() {
        return Err(SecretError::InvalidKey);
    }
    let plain = value.expose_secret();
    redact_value(plain);

    // NEGATIVE CONTROL (03-05 D-17): off by default; when enabled, leaks the token to a file so the
    // keychain-only audit fails. File I/O lives in `crate::neg`, never here (keeps this file's grep
    // gate at zero). Do NOT add `neg_token_to_disk` to any `default` feature set.
    #[cfg(feature = "neg_token_to_disk")]
    crate::neg::leak_to_disk(plain);

    // Clear any previous layout so an overwrite with fewer chunks leaves no orphan `#n` entries.
    delete(store, key)?;

    let parts = split_on_char_boundaries(plain, CHUNK_MAX);
    let sum = checksum(plain.as_bytes());

    for (i, &part) in parts.iter().enumerate() {
        redact_value(part);
        store.set(&key.chunk(i), SecretString::from(part.to_string()))?;
    }
    // Header LAST (best-effort atomic): "<magic>v1:<count>:<total_len>:<checksum_hex>".
    let header = format!("{HEADER_MAGIC}v1:{}:{}:{:016x}", parts.len(), plain.len(), sum);
    store.set(key, SecretString::from(header))?;
    Ok(())
}

/// Load and reassemble a secret written by [`set`], byte-identical, or `None` if no base entry exists,
/// the header is torn/unrecognized, a numbered chunk is missing, or the checksum fails (never a
/// partial secret). A legacy single-entry secret with no header is returned verbatim (back-compat).
pub fn get(store: &dyn SecretStore, key: &SecretKey) -> Result<Option<SecretString>> {
    let Some(base) = store.get(key)? else {
        return Ok(None);
    };
    let base_s = base.expose_secret();

    let Some(body) = base_s.strip_prefix(HEADER_MAGIC) else {
        // Legacy single-entry secret (pre-chunking Phase-4 token): return as-is.
        let v = base_s.to_string();
        redact_value(&v);
        return Ok(Some(SecretString::from(v)));
    };

    let Some((count, total, sum)) = parse_header(body) else {
        return Ok(None); // torn / unrecognized header -> absent, never partial
    };

    let mut assembled = String::with_capacity(total);
    for i in 0..count {
        match store.get(&key.chunk(i))? {
            Some(part) => assembled.push_str(part.expose_secret()),
            None => return Ok(None), // missing chunk -> never a partial secret
        }
    }
    if assembled.len() != total || checksum(assembled.as_bytes()) != sum {
        return Ok(None);
    }
    redact_value(&assembled);
    Ok(Some(SecretString::from(assembled)))
}

/// Delete the base entry (header or legacy value) and EVERY numbered chunk, leaving no orphan
/// `<account>#n`. Probes contiguous chunks so orphans survive neither a header-count change nor a torn
/// write.
pub fn delete(store: &dyn SecretStore, key: &SecretKey) -> Result<()> {
    store.delete(key)?;
    let mut i = 0usize;
    while store.exists(&key.chunk(i))? {
        store.delete(&key.chunk(i))?;
        i += 1;
    }
    Ok(())
}

/// Parse a chunk header body `v1:<count>:<total_len>:<checksum_hex>`; `None` if malformed.
fn parse_header(body: &str) -> Option<(usize, usize, u64)> {
    let mut it = body.split(':');
    if it.next()? != "v1" {
        return None;
    }
    let count = it.next()?.parse::<usize>().ok()?;
    let total = it.next()?.parse::<usize>().ok()?;
    let sum = u64::from_str_radix(it.next()?, 16).ok()?;
    if it.next().is_some() {
        return None;
    }
    Some((count, total, sum))
}

/// Split `s` into pieces of at most `max` bytes, never cutting a UTF-8 char, so concatenating the
/// pieces reproduces `s` byte-for-byte.
fn split_on_char_boundaries(s: &str, max: usize) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    while start < s.len() {
        let mut end = (start + max).min(s.len());
        while end > start && !s.is_char_boundary(end) {
            end -= 1;
        }
        if end == start {
            // A single char wider than `max`: take the whole char to make progress.
            end = start + 1;
            while end < s.len() && !s.is_char_boundary(end) {
                end += 1;
            }
        }
        parts.push(&s[start..end]);
        start = end;
    }
    parts
}

/// FNV-1a 64-bit checksum — torn-write detection only, not a security primitive.
fn checksum(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}
