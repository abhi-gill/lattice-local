// TEST-ONLY helper mirroring src-tauri/crates/vault-fs/src/read.rs (detect_eol, BOM, strict UTF-8).
import { createHash } from "node:crypto";
import type { Eol, NoteRead } from "../ipc/types";

export function detectEol(bytes: Uint8Array): Eol {
  let crlf = 0;
  let cr = 0;
  let lf = 0;
  for (let i = 0; i < bytes.length; i++) {
    const b = bytes[i];
    if (b === 0x0d && bytes[i + 1] === 0x0a) {
      crlf++;
      i++;
    } else if (b === 0x0d) cr++;
    else if (b === 0x0a) lf++;
  }
  if (!crlf && !cr) return "lf";
  if (crlf && !cr && !lf) return "crlf";
  if (!crlf && cr && !lf) return "cr";
  return "mixed";
}

/** Throws "not valid UTF-8" like the Rust reader refuses. Keeps a BOM as leading U+FEFF in text. */
export function noteFromBytes(bytes: Uint8Array): NoteRead {
  let text: string;
  try {
    text = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(bytes);
  } catch {
    throw new Error("not valid UTF-8");
  }
  return {
    text,
    sha256: createHash("sha256").update(bytes).digest("hex"),
    eol: detectEol(bytes),
    bom: bytes.length >= 3 && bytes[0] === 0xef && bytes[1] === 0xbb && bytes[2] === 0xbf,
    finalNewline: bytes.length > 0 && bytes[bytes.length - 1] === 0x0a,
  };
}
