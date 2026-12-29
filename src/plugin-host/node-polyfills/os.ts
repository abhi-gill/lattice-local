// Pure-JS `os` polyfill (05-16). NO IPC, NO grant — constant/host-derived values only.
//
// obsidian-git `require('os')` for `platform`/`homedir`/`tmpdir`/`EOL`. The real host OS is reported
// via the activation context's `platform` (D-13: `darwin`/`win32`/`linux`, mirroring `Platform`),
// so the plugin's platform branches match Lattice's. The webview has no real home/temp dir, so those
// return honest, inert POSIX-ish placeholders rather than leaking a real absolute host path.

export interface OsContext {
  /** Node-style platform string, derived from Platform/navigator at activation (D-13). */
  platform: string;
}

export function createOs(ctx: OsContext): Record<string, unknown> {
  const isWin = ctx.platform === "win32";
  const EOL = isWin ? "\r\n" : "\n";
  const platform = (): string => ctx.platform;
  const homedir = (): string => (isWin ? "C:\\Users\\lattice" : "/home/lattice");
  const tmpdir = (): string => (isWin ? "C:\\Temp" : "/tmp");

  const mod: Record<string, unknown> = {
    EOL,
    platform,
    arch: () => (isWin ? "x64" : "arm64"),
    type: () => (isWin ? "Windows_NT" : ctx.platform === "darwin" ? "Darwin" : "Linux"),
    release: () => "0.0.0",
    version: () => "Lattice",
    hostname: () => "lattice",
    homedir,
    tmpdir,
    endianness: () => "LE" as const,
    // Inert resource readings — plugins that branch on these still get sane, non-throwing values.
    cpus: () => [],
    totalmem: () => 0,
    freemem: () => 0,
    uptime: () => 0,
    loadavg: () => [0, 0, 0],
    networkInterfaces: () => ({}),
    userInfo: () => ({ username: "lattice", uid: -1, gid: -1, shell: null, homedir: homedir() }),
    constants: { signals: {}, errno: {} },
    // Obsolete aliases some bundles still read.
    getNetworkInterfaces: () => ({}),
  };
  mod.default = mod;
  return mod;
}
