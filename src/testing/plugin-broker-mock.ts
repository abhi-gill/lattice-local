// Test-only working mocks for the plugin_activate / plugin_fs / plugin_data brokers (05-14).
//
// The register-once surface (05-04) ships RED `notImplemented` stubs in mocks/plugins.ts so most
// vitest runs fail loudly if a broker is reached unexpectedly. The real-plugin tests (real-dfe,
// bytes-stable) need WORKING brokers to drive an unmodified plugin end-to-end, so they override the
// three brokers those plugins use with these in-memory implementations. The deny rules mirror the
// REAL Rust enforcement (D-07: reject `..` escape and `.git`/`.env` writes; `.obsidian` writes only
// under the plugin's own dir) so the adversarial fs-escape case is meaningfully caught here too —
// the authoritative enforcement is cargo-tested in 05-07; this mirrors it for the shim-side proof.
//
// Lives in src/testing (the sanctioned mock zone) so it may touch the mock-ipc transport; the
// plugin-host test files import it without importing @tauri-apps directly (D-04).
import type { DataOp, FsOp } from "../ipc/plugins";
import { registerMockCommand } from "./mock-ipc";

/** Minimal note store the brokers read/write. Bytes are snapshotted by the byte-stability harness. */
export interface BrokerVault {
  has(path: string): boolean;
  read(path: string): string;
  /** Write bytes at `path` (create or overwrite). The harness snapshots to detect any note write. */
  put(path: string, contents: string): void;
  remove(path: string): void;
  rename(from: string, to: string): void;
}

export interface BrokerRecord {
  fs: FsOp[];
  data: Array<{ op: string }>;
  activations: string[];
  /** Paths a write was DENIED for (escape / .git / .env) — the adversarial proof. */
  denied: string[];
}

export interface InstalledBrokers {
  record: BrokerRecord;
  /** The plugin's own data.json contents (in-memory; the only mutable file on activation, D-09). */
  dataStore: Map<string, unknown>;
  /** Mint a per-activation token + basePath (mirrors plugin_activate; token is the only identity). */
  token: string;
  basePath: string;
}

const rel = (p: string): string => p.replace(/^\/+/, "").replace(/\/+$/, "");

/** Mirror D-07 deny rules: `..` escape above root, and `.git`/`.env` writes. */
export function isDeniedWrite(path: string): boolean {
  const norm = rel(path);
  if (norm.split("/").includes("..")) return true;
  if (path.startsWith("/")) return true; // absolute escape
  if (norm === ".git" || norm.startsWith(".git/")) return true;
  if (norm === ".env" || norm.startsWith(".env/")) return true;
  return false;
}

export interface InstallOpts {
  vault: BrokerVault;
  basePath?: string;
  token?: string;
  /** Pre-seeded data.json for the plugin (loadData returns this). */
  initialData?: unknown;
}

/**
 * Install working plugin_activate / plugin_fs / plugin_data mocks. Returns the recorder so a test
 * can assert which broker ops a plugin reached (e.g. adapter.exists -> plugin_fs). Call
 * `installMockIpc()` once before this (the transport); registrations here override the RED stubs.
 */
export function installPluginBrokerMocks(opts: InstallOpts): InstalledBrokers {
  const basePath = opts.basePath ?? "/mock/vault";
  const token = opts.token ?? `tok-${Math.random().toString(36).slice(2)}`;
  const dataStore = new Map<string, unknown>();
  if (opts.initialData !== undefined) dataStore.set(token, opts.initialData);

  const record: BrokerRecord = { fs: [], data: [], activations: [], denied: [] };
  const vault = opts.vault;

  registerMockCommand("plugin_activate", (args) => {
    record.activations.push(String(args.id));
    return { token, grants: { allow: ["vault.fs"], deny: [] }, basePath };
  });

  registerMockCommand("plugin_fs", (args) => {
    const op = args.op as FsOp;
    record.fs.push(op);
    switch (op.op) {
      case "exists":
        return { exists: vault.has(op.path) };
      case "read":
        if (!vault.has(op.path)) throw `[plugin/not_found] ${op.path}`;
        return { contents: vault.read(op.path) };
      case "write": {
        if (isDeniedWrite(op.path)) {
          record.denied.push(op.path);
          throw `[plugin/denied] ${op.path}`;
        }
        vault.put(op.path, op.contents);
        return {};
      }
      case "mkdir":
        if (isDeniedWrite(op.path)) {
          record.denied.push(op.path);
          throw `[plugin/denied] ${op.path}`;
        }
        return {};
      case "remove":
        if (isDeniedWrite(op.path)) {
          record.denied.push(op.path);
          throw `[plugin/denied] ${op.path}`;
        }
        vault.remove(op.path);
        return {};
      case "rename":
        if (isDeniedWrite(op.from) || isDeniedWrite(op.to)) {
          record.denied.push(`${op.from}->${op.to}`);
          throw `[plugin/denied] ${op.from}->${op.to}`;
        }
        vault.rename(op.from, op.to);
        return {};
      case "list":
        return { entries: [] };
      default:
        throw `[plugin/not_implemented] plugin_fs ${(op as { op: string }).op}`;
    }
  });

  registerMockCommand("plugin_data", (args) => {
    const op = args.op as DataOp;
    record.data.push({ op: op.op });
    if (op.op === "save") {
      dataStore.set(token, op.data);
      return { data: op.data };
    }
    return { data: dataStore.get(token) ?? null };
  });

  // Keep the remaining brokers loud so an unexpected reach still fails (exec/http/grants/etc.).
  return { record, dataStore, token, basePath };
}
