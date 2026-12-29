// Pure model for the Connectors form: validation, origin comparison and error mapping.
// Client-side validation is UX only; the Rust side is authoritative (D-04). The draft deliberately has no
// secret-bearing field: the secret is a separate transient input owned by the form component (D-03).
import type { AuthKind, BrainSummary, LocalScope, NewBrain, PresetSummary, Transport } from "../../../ipc/brain-types";
import { parseBrainError } from "../../../ipc/brain-types";

export interface BrainDraft {
  name: string;
  /** Preset id this draft started from, or null for a custom brain. */
  presetId: string | null;
  endpoint: string;
  transport: Transport;
  auth: AuthKind;
  scopes: LocalScope[];
  allowPrivateNetwork: boolean;
  /** stdio: absolute path of the local program (never editable after the brain exists). */
  command: string;
  /** stdio: one argument per line. */
  argsText: string;
  /** stdio: NAME of the environment variable that receives the credential (never the value). */
  envVar: string;
  /** stdio brain being edited: its command is immutable, so command/args are not validated or sent. */
  stdioLocked: boolean;
}

export type FormField = "name" | "endpoint" | "transport" | "scopes" | "command" | "args" | "envVar";

const MAX_ARGS = 32;
const MAX_ARG_CHARS = 1024;
const MAX_COMMAND_CHARS = 1024;
const ENV_NAME = /^[A-Z][A-Z0-9_]{0,63}$/;
const DENIED_ENV = new Set(["PATH", "HOME", "USER", "SHELL", "TMPDIR", "LD_PRELOAD", "LD_LIBRARY_PATH"]);

/** Mirrors StdioSpec::validate (UX only; Rust is authoritative). */
export function isAbsoluteCommand(c: string): boolean {
  return c.startsWith("/") || /^[A-Za-z]:[\\/]/.test(c);
}

export function isValidEnvName(n: string): boolean {
  return ENV_NAME.test(n) && !DENIED_ENV.has(n) && !n.startsWith("DYLD_") && !n.startsWith("LATTICE_");
}

export function parseArgs(text: string): string[] {
  return text === "" ? [] : text.split("\n").map((l) => l.replace(/\r$/, "")).filter((l) => l !== "");
}

export interface Validation {
  ok: boolean;
  errors: Partial<Record<FormField, string>>;
}

export function emptyDraft(): BrainDraft {
  return {
    name: "",
    presetId: null,
    endpoint: "",
    transport: "http",
    auth: "bearer",
    scopes: ["read"],
    allowPrivateNetwork: false,
    command: "",
    argsText: "",
    envVar: "",
    stdioLocked: false,
  };
}

export function draftFromPreset(p: PresetSummary): BrainDraft {
  return { ...emptyDraft(), name: p.name, presetId: p.id, endpoint: p.endpoint, auth: p.auth, scopes: [...p.scopes] };
}

export function draftFromBrain(b: BrainSummary): BrainDraft {
  return {
    name: b.name,
    presetId: b.presetId,
    endpoint: b.endpoint,
    transport: b.transport,
    auth: b.auth,
    scopes: [...b.scopes],
    allowPrivateNetwork: b.allowPrivateNetwork,
    command: "",
    argsText: "",
    envVar: "",
    stdioLocked: b.transport === "stdio",
  };
}

export function draftToNewBrain(d: BrainDraft): NewBrain {
  if (d.transport === "stdio") {
    const env = d.auth === "bearer" ? d.envVar.trim() : "";
    return {
      name: d.name.trim(),
      endpoint: "",
      transport: "stdio",
      auth: d.auth,
      scopes: [...d.scopes],
      oauthScopes: [],
      presetId: null,
      allowPrivateNetwork: false,
      stdio: { command: d.command.trim(), args: parseArgs(d.argsText), credentialEnv: env === "" ? null : env },
    };
  }
  return {
    name: d.name.trim(),
    endpoint: d.endpoint.trim(),
    transport: d.transport,
    auth: d.auth,
    scopes: [...d.scopes],
    oauthScopes: [],
    presetId: d.presetId,
    allowPrivateNetwork: d.allowPrivateNetwork,
    stdio: null,
  };
}

const DEFAULT_PORT: Record<string, string> = { "http:": "80", "https:": "443" };
const CONTROL = /[\u0000-\u001f\u007f]/;

function isLocalHost(host: string): boolean {
  return host === "localhost" || host === "127.0.0.1" || host === "[::1]";
}

export function validateForm(d: BrainDraft): Validation {
  const errors: Validation["errors"] = {};
  const name = d.name.trim();
  if (name.length < 1 || name.length > 80) errors.name = "Name must be 1 to 80 characters.";
  else if (CONTROL.test(name)) errors.name = "Name cannot contain control characters.";

  if (d.transport === "stdio") {
    if (d.auth !== "none" && d.auth !== "bearer") errors.transport = "A local program can use no credential or a bearer credential.";
    if (!d.stdioLocked) {
      const command = d.command.trim();
      if (command === "") errors.command = "Enter the full path of the program.";
      else if (CONTROL.test(command) || command.length > MAX_COMMAND_CHARS) errors.command = "The program path is not valid.";
      else if (!isAbsoluteCommand(command)) errors.command = "The program path must be absolute (start with / or a drive letter).";
      const args = parseArgs(d.argsText);
      if (args.length > MAX_ARGS) errors.args = `At most ${MAX_ARGS} arguments.`;
      else if (args.some((a) => a.length > MAX_ARG_CHARS || a.includes("\u0000"))) errors.args = "An argument is too long or invalid.";
      const env = d.envVar.trim();
      if (d.auth === "bearer" && !isValidEnvName(env)) errors.envVar = "Use an uppercase variable name such as MY_BRAIN_TOKEN (not PATH, HOME, LD_*, DYLD_*, LATTICE_*).";
    }
  } else {
    let u: URL | null = null;
    try {
      u = new URL(d.endpoint.trim());
    } catch {
      u = null;
    }
    if (!u) errors.endpoint = "Enter a valid server URL.";
    else if (u.username !== "" || u.password !== "") errors.endpoint = "The URL cannot contain a username or password.";
    else if (u.protocol === "https:") {
      // ok
    } else if (u.protocol === "http:") {
      if (!(isLocalHost(u.hostname) && d.allowPrivateNetwork)) {
        errors.endpoint = "Plain http is only allowed for localhost with the private network option enabled.";
      }
    } else errors.endpoint = "The URL must start with https://.";
  }

  if (d.scopes.length === 0) errors.scopes = "Choose at least one local scope.";
  return { ok: Object.keys(errors).length === 0, errors };
}

/** Mirrors netpolicy::origin_of: lowercase scheme://host:port with the default port made explicit. */
export function originOf(url: string): string | null {
  try {
    const u = new URL(url.trim());
    if (u.protocol !== "http:" && u.protocol !== "https:") return null;
    return `${u.protocol}//${u.hostname.toLowerCase()}:${u.port || DEFAULT_PORT[u.protocol]}`;
  } catch {
    return null;
  }
}

export function endpointChangesOrigin(oldUrl: string, newUrl: string): boolean {
  const a = originOf(oldUrl);
  const b = originOf(newUrl);
  if (a === null || b === null) return oldUrl.trim() !== newUrl.trim();
  return a !== b;
}

const MESSAGES: Record<string, string> = {
  endpoint_blocked: "That server address is not allowed. Use https, or enable the private network option for a local server.",
  invalid: "Some details are not valid. Check the name and server URL.",
  unknown: "That brain no longer exists.",
  auth_required: "This brain needs a credential or sign-in.",
  scope: "This brain's local policy does not allow that action.",
  offline: "The server could not be reached.",
  not_implemented: "This is not available yet.",
  internal: "Something went wrong. Try again.",
};

/** Fixed user-facing sentences only; server-provided text is never echoed. */
export function describeError(e: unknown): string {
  const { code } = parseBrainError(e);
  return MESSAGES[code] ?? "Something went wrong. Try again.";
}
