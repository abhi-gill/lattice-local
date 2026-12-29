// Text utilities ported from the OKF oracle (dist/text-utils.js): code masking, link extraction,
// link-target classification, footnote-use scan, and a POSIX path resolver. Pure; no Node module imports
// (this runs in the webview). Regexes are copied verbatim (no new backtracking constructs).

/** Global (stateful) regexes: every use resets lastIndex first (parity hazard 7). */
export const LINK_RE = /\[[^\]]*\]\(([^)\s]+)(?:\s+"[^"]*")?\)/g;
export const FOOTNOTE_USE_RE = /(?<!\])\[\^([\w.-]+)\](?!:)/g;
const FENCE_RE = /^\s*(```+|~~~+)/;
const INLINE_CODE_RE = /`[^`]*`/g; // only used via String.replace, which resets lastIndex itself

/** Blank out fenced code, indented code and inline code, preserving line count and line lengths. */
export function maskCode(content: string): string {
  const lines = content.split(/\r?\n/);
  let fence: string | null = null;
  const masked = lines.map((line) => {
    const fenceMatch = FENCE_RE.exec(line);
    if (fence === null) {
      if (fenceMatch) {
        fence = (fenceMatch[1] as string).slice(0, 3);
        return " ".repeat(line.length);
      }
      if (/^(?: {4}|\t)/.test(line) && line.trim().length > 0) {
        return " ".repeat(line.length);
      }
      return line.replace(INLINE_CODE_RE, (m) => " ".repeat(m.length));
    }
    if (fenceMatch && (fenceMatch[1] as string).startsWith(fence)) fence = null;
    return " ".repeat(line.length);
  });
  return masked.join("\n");
}

export interface ExtractedLink {
  target: string;
  /** 1-based, offset by startLine. */
  line: number;
  /** 1-based. */
  column: number;
}

/** Markdown inline links outside code. `startLine` is the 1-based line of the first content line. */
export function extractLinks(content: string, startLine = 1): ExtractedLink[] {
  const links: ExtractedLink[] = [];
  const lines = maskCode(content).split(/\r?\n/);
  for (let i = 0; i < lines.length; i++) {
    const lineText = lines[i] as string;
    let match: RegExpExecArray | null;
    LINK_RE.lastIndex = 0;
    while ((match = LINK_RE.exec(lineText)) !== null) {
      links.push({ target: match[1] as string, line: startLine + i, column: match.index + 1 });
    }
  }
  LINK_RE.lastIndex = 0;
  return links;
}

/** Not a fragment-only link and not a URI scheme (`https:`, `mailto:`). */
export function isInternalLink(target: string): boolean {
  if (target.startsWith("#")) return false;
  if (/^[a-z][a-z0-9+.-]*:/i.test(target)) return false;
  return true;
}

export function stripLinkSuffix(target: string): string {
  return target.replace(/[#?].*$/, "");
}

/** Body text of a note: lines from the first body line (Fm.bodyStartLine) onwards. */
export function bodyOf(content: string, bodyStartLine: number): string {
  return content.split(/\r?\n/).slice(bodyStartLine - 1).join("\n");
}

/** Distinct footnote labels used (`[^id]`, not definitions) in already code-masked text, first-use order. */
export function footnoteUses(maskedBody: string): string[] {
  const seen = new Set<string>();
  FOOTNOTE_USE_RE.lastIndex = 0;
  let match: RegExpExecArray | null;
  while ((match = FOOTNOTE_USE_RE.exec(maskedBody)) !== null) seen.add(match[1] as string);
  FOOTNOTE_USE_RE.lastIndex = 0;
  return [...seen];
}

/**
 * POSIX path.resolve against the bundle root, returned as a root-relative key. Unlike a clamping
 * normaliser, `..` past the root is preserved as leading `..` segments, so the key can never equal
 * an in-bundle path (parity hazard 4: Node's resolve leaves the root and simply misses the file set).
 *  - `fromDir`: root-relative directory of the linking file ("" for the root)
 *  - `target`:  link target (already suffix-stripped); a leading "/" is bundle-absolute
 */
export function resolveBundlePath(fromDir: string, target: string): string {
  const rooted = target.startsWith("/");
  const parts = rooted ? target.split("/") : [...fromDir.split("/"), ...target.split("/")];
  const out: string[] = [];
  for (const part of parts) {
    if (part === "" || part === ".") continue;
    if (part === "..") {
      if (out.length > 0 && out[out.length - 1] !== "..") out.pop();
      else out.push(".."); // do NOT clamp at the root
    } else out.push(part);
  }
  return out.join("/");
}

/** Root-relative directory of a root-relative file path ("" for root-level files). */
export function dirnameOf(relPath: string): string {
  const i = relPath.lastIndexOf("/");
  return i === -1 ? "" : relPath.slice(0, i);
}
