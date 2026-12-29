// Test-only mock of the 9 auth_* commands (03-04, D-09/D-10/D-13). Every command name has a handler;
// the `password` argument is redacted on receipt — credentials are never retained. 03-17 fills the
// behaviors with an in-memory account + editable-preset + custom-issuer model so the auth UI
// (SignIn/ProviderPresets) is driveable under vitest + Playwright. No wrapper ever returns a token:
// tokens live only in the keychain Rust-side (D-13); the webview sees booleans, a subject id, phase
// words (auth:phase) and secret-free preset/provider config.
import type { AuthPresetSummary, AuthProviderSummary, AuthStatus, IssuerConfig } from "../../ipc/auth";
import { AUTH_COMMANDS } from "../../ipc/auth";
import { emitEvent, registerMockCommand, type MockHandler } from "../mock-ipc";

/** Argument names that could carry a secret; redacted before a call is recorded. */
const SECRET_ARGS = new Set(["password", "value"]);
const DROPPED = "<dropped>";

export interface AuthMockState {
  /** Every received call; secret-like args (password) are replaced with "<dropped>". */
  calls: Array<{ name: string; args: Record<string, unknown> }>;
  status: AuthStatus;
  presets: AuthPresetSummary[];
  /** Custom OIDC issuers added at runtime (AUTH-03) plus presets configured with a client_id. */
  providers: AuthProviderSummary[];
  /** When false, auth_oauth_begin stays in "waiting" (tests drive completion); default true. */
  oauthAutoComplete: boolean;
  nextProviderId: number;
}

/** D-10: Google/GitHub/Microsoft ship as EDITABLE presets with an EMPTY client_id (BYO public PKCE client). */
function defaultPresets(): AuthPresetSummary[] {
  return [
    { id: "google", name: "Google", issuer_url: "https://accounts.google.com", client_id: "", has_client_id: false, scopes: ["openid", "email", "profile"], kind: "Oidc" },
    { id: "github", name: "GitHub", issuer_url: "https://github.com/login/oauth", client_id: "", has_client_id: false, scopes: ["read:user"], kind: "OAuth2" },
    { id: "microsoft", name: "Microsoft", issuer_url: "https://login.microsoftonline.com/common/v2.0", client_id: "", has_client_id: false, scopes: ["openid", "email"], kind: "Oidc" },
  ];
}

function initialState(): AuthMockState {
  return {
    calls: [],
    status: { signed_in: false, kind: "Account", subject: null },
    presets: defaultPresets(),
    providers: [],
    oauthAutoComplete: true,
    nextProviderId: 1,
  };
}

export const authMock: AuthMockState = initialState();

export function resetAuthMock(): void {
  Object.assign(authMock, initialState());
}

const behaviors: Partial<Record<(typeof AUTH_COMMANDS)[number], MockHandler>> = {
  auth_status: () => ({ ...authMock.status }),
  auth_account_create: (args) => {
    authMock.status = { signed_in: true, kind: "Account", subject: String(args.username ?? "") };
    return { ...authMock.status };
  },
  auth_account_login: (args) => {
    authMock.status = { signed_in: true, kind: "Account", subject: String(args.username ?? "") };
    return { ...authMock.status };
  },
  auth_logout: () => {
    authMock.status = { signed_in: false, kind: authMock.status.kind, subject: null };
    return undefined;
  },
  auth_preset_list: () => authMock.presets.map((p) => ({ ...p })),
  auth_provider_set: (args) => {
    const cfg = args.config as IssuerConfig;
    if (!cfg.issuer_url) throw "[auth/invalid_issuer] issuer_url required";
    const summary: AuthProviderSummary = {
      id: `oidc-${authMock.nextProviderId++}`,
      name: cfg.issuer_url,
      issuer_url: cfg.issuer_url,
      kind: "Oidc",
    };
    authMock.providers.push(summary);
    return { ...summary };
  },
  auth_provider_remove: (args) => {
    const id = String(args.providerId);
    authMock.providers = authMock.providers.filter((p) => p.id !== id);
    return undefined;
  },
  auth_oauth_begin: async (args) => {
    const providerId = String(args.providerId);
    // Phase words only: never a URL, code, state or token (D-13).
    await emitEvent("auth:phase", { provider_id: providerId, phase: "started" });
    await emitEvent("auth:phase", { provider_id: providerId, phase: "waiting" });
    if (authMock.oauthAutoComplete) {
      authMock.status = { signed_in: true, kind: "OAuth2", subject: `sub-${providerId}` };
      await emitEvent("auth:phase", { provider_id: providerId, phase: "success" });
    }
    return undefined;
  },
  auth_oauth_cancel: async () => {
    await emitEvent("auth:phase", { provider_id: "", phase: "cancelled" });
    return undefined;
  },
};

function redact(args: Record<string, unknown>): Record<string, unknown> {
  return Object.fromEntries(Object.entries(args).map(([k, v]) => [k, SECRET_ARGS.has(k) ? DROPPED : v]));
}

export const authMockHandlers: Record<string, MockHandler> = {};

for (const name of AUTH_COMMANDS) {
  const impl = behaviors[name];
  const handler: MockHandler = (args) => {
    authMock.calls.push({ name, args: redact(args) });
    if (!impl) throw `[auth/not_implemented] ${name}`;
    return impl(args);
  };
  authMockHandlers[name] = handler;
  registerMockCommand(name, handler);
}
