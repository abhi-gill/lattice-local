import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { flushSync, mount, tick, unmount } from "svelte";
import { installMockIpc } from "../../testing/mock-ipc";
import { authMock, resetAuthMock } from "../../testing/mocks/auth";
import { uiBus } from "../../app/ui-bus";
import { __resetAuthStore } from "./auth-store";
import SignIn from "./SignIn.svelte";

beforeAll(() => installMockIpc());
let app: ReturnType<typeof mount> | undefined;
beforeEach(() => {
  resetAuthMock();
  __resetAuthStore();
});
afterEach(() => {
  if (app) unmount(app);
  app = undefined;
  document.body.replaceChildren();
  vi.restoreAllMocks();
});

const settle = async () => {
  for (let i = 0; i < 10; i++) {
    await new Promise((r) => setTimeout(r, 0));
    await tick();
  }
  flushSync();
};
const q = (id: string) => document.querySelector<HTMLElement>(`[data-testid="${id}"]`);
const all = (id: string) => [...document.querySelectorAll<HTMLElement>(`[data-testid="${id}"]`)];
const type = (id: string, v: string) => {
  const el = q(id) as HTMLInputElement;
  el.value = v;
  el.dispatchEvent(new Event("input", { bubbles: true }));
};
const click = async (id: string) => {
  q(id)!.click();
  await settle();
};

async function openAuth() {
  app = mount(SignIn, { target: document.body });
  await settle();
  uiBus.trigger("openAuthSettings");
  await settle();
}

const callNames = () => authMock.calls.map((c) => c.name);
const PASSWORD = "pw-canary-never-rendered";

describe("Auth settings UI", () => {
  it("opens on openAuthSettings and loads over auth_* wrappers", async () => {
    await openAuth();
    expect(q("auth-settings")).not.toBeNull();
    expect(callNames()).toContain("auth_status");
    expect(callNames()).toContain("auth_preset_list");
  });

  it("built-in account login: calls auth_account_login, shows signed-in, never renders the password", async () => {
    await openAuth();
    await click("account-mode-login");
    type("account-server", "https://sync.example.test");
    type("account-username", "alice");
    type("account-password", PASSWORD);
    await settle();
    await click("account-submit");
    expect(callNames()).toContain("auth_account_login");
    expect(q("auth-signed-in")?.textContent).toContain("alice");
    // The password must never appear in rendered text (it lived only in the input, now cleared).
    expect(document.body.textContent ?? "").not.toContain(PASSWORD);
    // And the account command recorded it as dropped (never retained).
    const login = authMock.calls.find((c) => c.name === "auth_account_login");
    expect(login?.args.password).toBe("<dropped>");
  });

  it("built-in account create: calls auth_account_create", async () => {
    await openAuth();
    await click("account-mode-create");
    type("account-server", "https://sync.example.test");
    type("account-username", "bob");
    type("account-password", PASSWORD);
    await settle();
    await click("account-submit");
    expect(callNames()).toContain("auth_account_create");
  });

  it("presets render Google/GitHub/Microsoft with EMPTY editable client_id defaults (D-10)", async () => {
    await openAuth();
    const items = all("preset-item");
    expect(items.length).toBe(3);
    const names = all("preset-name").map((n) => n.textContent);
    expect(names).toEqual(["Google", "GitHub", "Microsoft"]);
    for (const input of all("preset-client-id")) {
      expect((input as HTMLInputElement).value).toBe("");
    }
  });

  it("custom-issuer form posts {issuer_url, client_id, scopes} via auth_provider_set", async () => {
    await openAuth();
    type("issuer-url", "https://issuer.example.test");
    type("issuer-client-id", "my-public-client");
    type("issuer-scopes", "openid, email, profile");
    await settle();
    await click("issuer-add");
    const set = authMock.calls.find((c) => c.name === "auth_provider_set");
    expect(set).toBeDefined();
    const cfg = set?.args.config as { issuer_url: string; client_id: string; scopes: string[] };
    expect(cfg.issuer_url).toBe("https://issuer.example.test");
    expect(cfg.client_id).toBe("my-public-client");
    expect(cfg.scopes).toEqual(["openid", "email", "profile"]);
  });

  it("preset OAuth sign-in surfaces auth:phase words and never renders a token", async () => {
    await openAuth();
    const google = document.querySelector<HTMLElement>('[data-preset="google"] [data-testid="preset-signin"]');
    google!.click();
    await settle();
    expect(callNames()).toContain("auth_oauth_begin");
    // Auto-completes to success in the mock; phase word is shown, status becomes signed-in (OAuth2).
    expect(q("auth-signed-in")?.textContent).toContain("OAuth2");
    // No token-shaped string is ever present in the rendered DOM.
    const text = document.body.textContent ?? "";
    expect(text).not.toContain("AGE-SECRET-KEY");
    expect(text.toLowerCase()).not.toContain("bearer ");
  });
});
