// App-wide auth UI state (AUTH-01..03). Talks to the auth subsystem ONLY through the typed `auth_*` ipc
// wrappers and the secret-free `auth:phase` stream (D-13): the account password crosses as a call param
// and is never retained; tokens live only in the keychain Rust-side and NEVER reach this store. The UI
// reads booleans, a subject id, phase words and secret-free preset/issuer config — nothing token-shaped.
import {
  authStatus,
  beginAuthOAuth,
  cancelAuthOAuth,
  createAccount,
  listAuthPresets,
  login,
  logout,
  removeAuthProvider,
  setAuthProvider,
  type AuthPresetSummary,
  type AuthProviderSummary,
  type AuthStatus,
  type IssuerConfig,
} from "../../ipc/auth";
import { onAuthPhase } from "../../ipc/events";

type Listener = () => void;

export class AuthStore {
  status: AuthStatus | null = null;
  presets: AuthPresetSummary[] = [];
  /** Custom OIDC issuers added this session (AUTH-03). There is no list command, so the store tracks them. */
  customProviders: AuthProviderSummary[] = [];
  /** providerId -> latest sign-in phase word (started|waiting|success|failed|cancelled); nothing else kept. */
  phase: Record<string, string> = {};
  error: string | null = null;

  private listeners = new Set<Listener>();
  private unlistens: Array<() => void> = [];
  private disposed = false;
  private loaded = false;
  private loading: Promise<void> | null = null;

  subscribe(fn: Listener): () => void {
    this.listeners.add(fn);
    return () => this.listeners.delete(fn);
  }

  private emit(): void {
    for (const fn of [...this.listeners]) fn();
  }

  async load(): Promise<void> {
    if (this.loaded) return;
    if (this.loading) return this.loading;
    this.loading = (async () => {
      await this.refresh();
      await this.subscribeEvents();
      this.loaded = true;
    })();
    return this.loading;
  }

  async refresh(): Promise<void> {
    try {
      const [status, presets] = await Promise.all([authStatus(), listAuthPresets()]);
      if (this.disposed) return;
      this.status = status;
      this.presets = presets;
      this.error = null;
    } catch (e) {
      this.error = String(e);
    }
    this.emit();
  }

  private async subscribeEvents(): Promise<void> {
    const u = await onAuthPhase((e) => {
      this.phase = { ...this.phase, [e.provider_id]: e.phase };
      this.emit();
      if (e.phase === "success") void this.refresh().catch(() => undefined);
    });
    if (this.disposed) u();
    else this.unlistens.push(u);
  }

  async createAccount(serverUrl: string, username: string, password: string): Promise<void> {
    this.error = null;
    try {
      this.status = await createAccount(serverUrl, username, password);
    } catch (e) {
      this.error = String(e);
    }
    this.emit();
  }

  async login(serverUrl: string, username: string, password: string): Promise<void> {
    this.error = null;
    try {
      this.status = await login(serverUrl, username, password);
    } catch (e) {
      this.error = String(e);
    }
    this.emit();
  }

  async logout(): Promise<void> {
    await logout();
    await this.refresh();
  }

  /** Add a custom OIDC issuer (AUTH-03): {issuer_url, client_id, scopes}. Returns the new provider id. */
  async addIssuer(config: IssuerConfig): Promise<string> {
    const summary = await setAuthProvider(config);
    this.customProviders = [...this.customProviders, summary];
    this.emit();
    return summary.id;
  }

  async removeIssuer(id: string): Promise<void> {
    await removeAuthProvider(id);
    this.customProviders = this.customProviders.filter((p) => p.id !== id);
    this.emit();
  }

  /** Start the OAuth/OIDC PKCE loopback sign-in for a preset or custom issuer. Progress arrives via auth:phase. */
  async beginOAuth(providerId: string): Promise<void> {
    this.error = null;
    try {
      await beginAuthOAuth(providerId);
    } catch (e) {
      this.error = String(e);
      this.emit();
    }
  }

  async cancelOAuth(): Promise<void> {
    await cancelAuthOAuth();
  }

  dispose(): void {
    this.disposed = true;
    for (const u of this.unlistens.splice(0)) u();
    this.listeners.clear();
  }
}

let singleton: AuthStore | null = null;

export function getAuthStore(): AuthStore {
  singleton ??= new AuthStore();
  return singleton;
}

/** Test-only: drop the singleton so each test starts clean. */
export function __resetAuthStore(): void {
  singleton?.dispose();
  singleton = null;
}
