// Typed wrappers for the register-once auth_* command surface (03-04, D-09/D-10/D-13). TS mirror of
// the `auth` crate DTOs. Field names match the Rust serde output (snake_case fields; the AuthKind
// enum serializes as its PascalCase variant names). Tauri converts snake_case params to camelCase.
//
// Secret posture (D-13, AUTH-04): tokens live ONLY in the OS keychain — no wrapper returns a token.
// Credentials cross as the `password` param on the account commands, never as a command name.
import { invoke } from "@tauri-apps/api/core";

/**
 * Sign-in mechanism. Mirrors the Rust `AuthKind` enum (no serde rename → PascalCase variants). Named
 * `AuthMechanism` in TS to avoid colliding with brain-types' unrelated `AuthKind`
 * ("none"|"bearer"|"oauth").
 */
export type AuthMechanism = "Account" | "Oidc" | "OAuth2";

/** Non-secret sign-in status: booleans + the subject id only. */
export interface AuthStatus {
  signed_in: boolean;
  kind: AuthMechanism;
  subject: string | null;
}

/** Editable OAuth/OIDC preset summary (D-10). Secret-free: public PKCE `client_id`, no client secret. */
export interface AuthPresetSummary {
  id: string;
  name: string;
  issuer_url: string;
  /** Public PKCE client id (editable; empty in shipped defaults). Public, not a secret. */
  client_id: string;
  has_client_id: boolean;
  scopes: string[];
  kind: AuthMechanism;
}

/** Summary of a configured provider (preset or custom issuer). Secret-free. */
export interface AuthProviderSummary {
  id: string;
  name: string;
  issuer_url: string;
  kind: AuthMechanism;
}

/** Custom OIDC issuer config (AUTH-03). Secret-free: issuer URL + BYO public client_id + scopes. */
export interface IssuerConfig {
  issuer_url: string;
  client_id: string;
  scopes: string[];
}

/** Every auth command, exactly once. Must equal the auth_* lines of src-tauri/commands.list (D-03). */
export const AUTH_COMMANDS = [
  "auth_status",
  "auth_account_create",
  "auth_account_login",
  "auth_logout",
  "auth_preset_list",
  "auth_provider_set",
  "auth_provider_remove",
  "auth_oauth_begin",
  "auth_oauth_cancel",
] as const;

export type AuthCommand = (typeof AUTH_COMMANDS)[number];

export function authStatus(): Promise<AuthStatus> {
  return invoke<AuthStatus>("auth_status");
}

/** Creates a built-in account (D-09). `password` is a param, never stored client-side. */
export function createAccount(serverUrl: string, username: string, password: string): Promise<AuthStatus> {
  return invoke<AuthStatus>("auth_account_create", { serverUrl, username, password });
}

/** Signs in to a built-in account (D-09). `password` is a param, never stored client-side. */
export function login(serverUrl: string, username: string, password: string): Promise<AuthStatus> {
  return invoke<AuthStatus>("auth_account_login", { serverUrl, username, password });
}

export function logout(): Promise<void> {
  return invoke<void>("auth_logout");
}

export function listAuthPresets(): Promise<AuthPresetSummary[]> {
  return invoke<AuthPresetSummary[]>("auth_preset_list");
}

export function setAuthProvider(config: IssuerConfig): Promise<AuthProviderSummary> {
  return invoke<AuthProviderSummary>("auth_provider_set", { config });
}

export function removeAuthProvider(providerId: string): Promise<void> {
  return invoke<void>("auth_provider_remove", { providerId });
}

/** Starts the OAuth 2.1 / OIDC PKCE loopback sign-in; result goes Rust-side (keychain), not here. */
export function beginAuthOAuth(providerId: string): Promise<void> {
  return invoke<void>("auth_oauth_begin", { providerId });
}

export function cancelAuthOAuth(): Promise<void> {
  return invoke<void>("auth_oauth_cancel");
}
