// Minimal Node typings for lint tests (avoids adding @types/node outside the approved package list).
declare const __dirname: string;
declare module "node:path" {
  const path: { resolve(...p: string[]): string; join(...p: string[]): string };
  export default path;
}
declare module "node:fs" {
  const fs: {
    cpSync(src: string, dest: string, opts?: { recursive?: boolean }): void;
    mkdtempSync(prefix: string): string;
    mkdirSync(p: string, opts?: { recursive?: boolean }): void;
    readFileSync(p: string, enc: string): string;
    writeFileSync(p: string, data: string): void;
    existsSync(p: string): boolean;
    readdirSync(p: string, opts: { withFileTypes: true }): { name: string; isDirectory(): boolean; isFile(): boolean }[];
    rmSync(p: string, opts?: { recursive?: boolean; force?: boolean }): void;
  };
  export default fs;
}
declare module "node:crypto" {
  export function createHash(alg: string): { update(d: string | Uint8Array): { digest(enc: string): string } };
}
declare module "node:os" {
  const os: { tmpdir(): string };
  export default os;
}
declare module "node:child_process" {
  export function spawnSync(
    cmd: string,
    args: string[],
    opts?: { encoding?: string; cwd?: string; env?: Record<string, string> },
  ): { status: number | null; stdout: string; stderr: string };
}
declare module "*.mjs" {
  export function audit(root?: string, opts?: { release?: boolean }): string[];
  export function scan(paths: string[]): string[];
}
