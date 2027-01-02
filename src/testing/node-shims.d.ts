// Minimal ambient typings for the few node: modules used by TEST-ONLY code
// (@types/node is intentionally not a dependency).
declare module "node:crypto" {
  export function createHash(alg: string): { update(data: Uint8Array | string): { digest(enc: "hex"): string } };
}
declare module "node:fs" {
  export function readFileSync(path: string): Uint8Array;
  export function readFileSync(path: string, encoding: "utf8" | "base64"): string;
  export function writeFileSync(path: string, data: string | Uint8Array): void;
  export function existsSync(path: string): boolean;
  export function mkdtempSync(prefix: string): string;
  export function mkdirSync(path: string, opts?: { recursive?: boolean }): void;
  export function renameSync(from: string, to: string): void;
  export function realpathSync(path: string): string;
  export function rmSync(path: string, opts?: { recursive?: boolean; force?: boolean }): void;
  export function statSync(path: string): { size: number; mtimeMs: number; isFile(): boolean; isDirectory(): boolean };
  export function readdirSync(
    path: string,
    opts: { withFileTypes: true },
  ): { name: string; isDirectory(): boolean; isFile(): boolean }[];
}
declare module "node:module" {
  export function createRequire(url: string): { resolve(id: string): string };
}
declare module "node:path" {
  export function join(...parts: string[]): string;
  export function resolve(...parts: string[]): string;
  export function relative(from: string, to: string): string;
  export function extname(p: string): string;
}
declare module "node:os" {
  export function homedir(): string;
  export function tmpdir(): string;
}
declare module "node:child_process" {
  export function spawnSync(
    command: string,
    args: string[],
    opts?: { encoding?: "utf8"; maxBuffer?: number },
  ): {
    status: number | null;
    signal: string | null;
    error?: Error;
    stdout: string;
    stderr: string;
  };
  /** A streamed child pipe (data chunks expose `toString(encoding?)`). */
  export interface ChildStream {
    on(event: "data", listener: (chunk: { toString(encoding?: string): string }) => void): void;
    on(event: "end", listener: () => void): void;
    on(event: string, listener: (chunk: { toString(encoding?: string): string }) => void): void;
  }
  export interface ChildProcess {
    stdout: ChildStream | null;
    stderr: ChildStream | null;
    on(event: "close", listener: (code: number | null) => void): void;
    on(event: "error", listener: (err: Error) => void): void;
    on(event: string, listener: (arg?: unknown) => void): void;
    kill(signal?: string): void;
  }
  export function spawn(
    command: string,
    args: string[],
    opts?: { cwd?: string; env?: Record<string, string>; stdio?: string | string[] },
  ): ChildProcess;
  /** Returns captured stdout (`toString(encoding?)` for utf8). Throws on non-zero exit. */
  export function execFileSync(
    command: string,
    args: string[],
    opts?: { cwd?: string; stdio?: string | string[] },
  ): { toString(encoding?: string): string };
}
declare const __dirname: string;
declare const process: {
  env: Record<string, string | undefined>;
  versions: Record<string, string | undefined>;
  execPath: string;
  cwd(): string;
};
