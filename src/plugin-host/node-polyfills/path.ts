// Pure-JS `path` polyfill (05-16, Pattern 2 node-builtins map). NO IPC, NO grant — path math only.
//
// Obsidian plugins that assume a Node runtime (`require('path')` / `require('node:path')`) get this.
// Lattice is macOS-first and the vault/broker speak POSIX, so this implements the POSIX `path`
// semantics (forward slashes). The algorithm mirrors Node's `path-browserify` posix implementation
// (MIT) for `normalize`/`join`/`resolve`/`relative` so edge cases (`..`, `.`, trailing slash,
// absolute vs relative) match what obsidian-git's 30+ `path.*` call sites expect.
//
// Windows note (cross-platform, CLAUDE.md): the vault layer normalises to `/`; a Windows build keeps
// using POSIX joins for vault-relative paths. Native OS paths never flow through the plugin layer.

/** Resolve `.`/`..` segments in a POSIX path. `allowAboveRoot` keeps leading `..` on a relative path. */
function normalizeStringPosix(path: string, allowAboveRoot: boolean): string {
  let res = "";
  let lastSegmentLength = 0;
  let lastSlash = -1;
  let dots = 0;
  let code = 0;
  for (let i = 0; i <= path.length; ++i) {
    if (i < path.length) code = path.charCodeAt(i);
    else if (code === 47 /* / */) break;
    else code = 47;

    if (code === 47) {
      if (lastSlash === i - 1 || dots === 1) {
        // noop — empty segment or `.`
      } else if (lastSlash !== i - 1 && dots === 2) {
        if (res.length < 2 || lastSegmentLength !== 2 || res.charCodeAt(res.length - 1) !== 46 || res.charCodeAt(res.length - 2) !== 46) {
          if (res.length > 2) {
            const lastSlashIndex = res.lastIndexOf("/");
            if (lastSlashIndex !== res.length - 1) {
              res = lastSlashIndex === -1 ? "" : res.slice(0, lastSlashIndex);
              lastSegmentLength = res.length - 1 - res.lastIndexOf("/");
              lastSlash = i;
              dots = 0;
              continue;
            }
          } else if (res.length === 2 || res.length === 1) {
            res = "";
            lastSegmentLength = 0;
            lastSlash = i;
            dots = 0;
            continue;
          }
        }
        if (allowAboveRoot) {
          res += res.length > 0 ? "/.." : "..";
          lastSegmentLength = 2;
        }
      } else {
        if (res.length > 0) res += "/" + path.slice(lastSlash + 1, i);
        else res = path.slice(lastSlash + 1, i);
        lastSegmentLength = i - lastSlash - 1;
      }
      lastSlash = i;
      dots = 0;
    } else if (code === 46 /* . */ && dots !== -1) {
      ++dots;
    } else {
      dots = -1;
    }
  }
  return res;
}

export function normalize(path: string): string {
  if (path.length === 0) return ".";
  const isAbsolute = path.charCodeAt(0) === 47;
  const trailingSeparator = path.charCodeAt(path.length - 1) === 47;
  let p = normalizeStringPosix(path, !isAbsolute);
  if (p.length === 0 && !isAbsolute) p = ".";
  if (p.length > 0 && trailingSeparator) p += "/";
  return isAbsolute ? "/" + p : p;
}

export function isAbsolute(path: string): boolean {
  return path.length > 0 && path.charCodeAt(0) === 47;
}

export function join(...args: string[]): string {
  if (args.length === 0) return ".";
  let joined: string | undefined;
  for (const arg of args) {
    if (arg.length > 0) {
      if (joined === undefined) joined = arg;
      else joined += "/" + arg;
    }
  }
  if (joined === undefined) return ".";
  return normalize(joined);
}

export function resolve(...args: string[]): string {
  let resolvedPath = "";
  let resolvedAbsolute = false;
  for (let i = args.length - 1; i >= -1 && !resolvedAbsolute; i--) {
    const path = i >= 0 ? args[i] : posixCwd();
    if (path.length === 0) continue;
    resolvedPath = path + "/" + resolvedPath;
    resolvedAbsolute = path.charCodeAt(0) === 47;
  }
  const normalized = normalizeStringPosix(resolvedPath, !resolvedAbsolute);
  if (resolvedAbsolute) return "/" + normalized;
  return normalized.length > 0 ? normalized : ".";
}

/** The cwd `resolve()` falls back to. Plugins run in the webview; "/" is the only honest root. */
function posixCwd(): string {
  return "/";
}

export function relative(from: string, to: string): string {
  if (from === to) return "";
  const fromR = resolve(from);
  const toR = resolve(to);
  if (fromR === toR) return "";
  const fromParts = fromR.slice(1).split("/");
  const toParts = toR.slice(1).split("/");
  const length = Math.min(fromParts.length, toParts.length);
  let samePartsLength = length;
  for (let i = 0; i < length; i++) {
    if (fromParts[i] !== toParts[i]) {
      samePartsLength = i;
      break;
    }
  }
  const outputParts: string[] = [];
  for (let i = samePartsLength; i < fromParts.length; i++) {
    if (fromParts[i] !== "") outputParts.push("..");
  }
  for (let i = samePartsLength; i < toParts.length; i++) {
    if (toParts[i] !== "") outputParts.push(toParts[i]!);
  }
  return outputParts.join("/");
}

export function dirname(path: string): string {
  if (path.length === 0) return ".";
  const hasRoot = path.charCodeAt(0) === 47;
  let end = -1;
  let matchedSlash = true;
  for (let i = path.length - 1; i >= 1; --i) {
    if (path.charCodeAt(i) === 47) {
      if (!matchedSlash) {
        end = i;
        break;
      }
    } else {
      matchedSlash = false;
    }
  }
  if (end === -1) return hasRoot ? "/" : ".";
  if (hasRoot && end === 1) return "//";
  return path.slice(0, end);
}

export function basename(path: string, ext?: string): string {
  let start = 0;
  let end = -1;
  let matchedSlash = true;
  for (let i = path.length - 1; i >= 0; --i) {
    if (path.charCodeAt(i) === 47) {
      if (!matchedSlash) {
        start = i + 1;
        break;
      }
    } else if (end === -1) {
      matchedSlash = false;
      end = i + 1;
    }
  }
  if (end === -1) return "";
  let base = path.slice(start, end);
  if (ext && base.endsWith(ext) && base !== ext) base = base.slice(0, base.length - ext.length);
  return base;
}

export function extname(path: string): string {
  let startDot = -1;
  let startPart = 0;
  let end = -1;
  let matchedSlash = true;
  let preDotState = 0;
  for (let i = path.length - 1; i >= 0; --i) {
    const code = path.charCodeAt(i);
    if (code === 47) {
      if (!matchedSlash) {
        startPart = i + 1;
        break;
      }
      continue;
    }
    if (end === -1) {
      matchedSlash = false;
      end = i + 1;
    }
    if (code === 46) {
      if (startDot === -1) startDot = i;
      else if (preDotState !== 1) preDotState = 1;
    } else if (startDot !== -1) {
      preDotState = -1;
    }
  }
  if (startDot === -1 || end === -1 || preDotState === 0 || (preDotState === 1 && startDot === end - 1 && startDot === startPart + 1)) {
    return "";
  }
  return path.slice(startDot, end);
}

export interface ParsedPath {
  root: string;
  dir: string;
  base: string;
  ext: string;
  name: string;
}

export function parse(path: string): ParsedPath {
  const ret: ParsedPath = { root: "", dir: "", base: "", ext: "", name: "" };
  if (path.length === 0) return ret;
  const isAbs = path.charCodeAt(0) === 47;
  ret.root = isAbs ? "/" : "";
  ret.base = basename(path);
  ret.ext = extname(ret.base);
  ret.name = ret.ext ? ret.base.slice(0, ret.base.length - ret.ext.length) : ret.base;
  const dir = dirname(path);
  ret.dir = dir === "." && !isAbs ? "" : dir;
  return ret;
}

export function format(pathObject: Partial<ParsedPath>): string {
  const dir = pathObject.dir || pathObject.root || "";
  const base = pathObject.base || `${pathObject.name || ""}${pathObject.ext || ""}`;
  if (!dir) return base;
  return dir === pathObject.root ? `${dir}${base}` : `${dir}/${base}`;
}

export const sep = "/";
export const delimiter = ":";

/** The `path` module object the resolver returns for `require('path')`. `posix`/`default` self-refer. */
export function createPath(): Record<string, unknown> {
  const mod: Record<string, unknown> = {
    normalize,
    isAbsolute,
    join,
    resolve,
    relative,
    dirname,
    basename,
    extname,
    parse,
    format,
    sep,
    delimiter,
  };
  mod.posix = mod;
  // `win32` is intentionally the same posix engine (vault paths are posix); never native Windows I/O.
  mod.win32 = mod;
  mod.default = mod;
  return mod;
}
