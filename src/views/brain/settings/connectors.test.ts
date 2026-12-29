import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { flushSync, mount, tick, unmount } from "svelte";
import { installMockIpc } from "../../../testing/mock-ipc";
import { brainMock, resetBrainMock, seedBrains } from "../../../testing/mocks/brain";
import { uiBus } from "../../../app/ui-bus";
import ConnectorsModal from "./ConnectorsModal.svelte";
import { draftToNewBrain, emptyDraft, validateForm, type BrainDraft } from "./connectors-model";

beforeAll(() => installMockIpc());
let app: ReturnType<typeof mount> | undefined;
beforeEach(() => resetBrainMock());
afterEach(() => {
  if (app) unmount(app);
  app = undefined;
  document.body.replaceChildren();
  vi.restoreAllMocks();
});

const SECRET = "s3cret-credential-value";
const settle = async () => {
  for (let i = 0; i < 8; i++) {
    await new Promise((r) => setTimeout(r, 0));
    await tick();
  }
  flushSync();
};
const q = (id: string) => document.querySelector<HTMLElement>(`[data-testid="${id}"]`);
const input = (id: string) => q(id) as HTMLInputElement;
const type = (id: string, v: string) => {
  const el = input(id);
  el.value = v;
  el.dispatchEvent(new Event("input", { bubbles: true }));
};
const click = async (id: string) => {
  q(id)!.click();
  await settle();
};
const choose = async (id: string, v: string) => {
  const el = q(id) as HTMLSelectElement;
  el.value = v;
  el.dispatchEvent(new Event("change", { bubbles: true }));
  await settle();
};

async function openModal() {
  app = mount(ConnectorsModal, { target: document.body });
  await settle();
  uiBus.trigger("openConnectors");
  await settle();
}
const callNames = () => brainMock.calls.map((c) => c.name);

describe("ConnectorsModal", () => {
  it("opens on openConnectors and shows the empty state", async () => {
    await openModal();
    expect(q("connectors-empty")?.textContent).toContain("No brains configured");
  });

  it("add from preset then credential: credential_input_cleared_after_save", async () => {
    await openModal();
    await click("connectors-add");
    await choose("brain-form-preset", "gbrain");
    expect(input("brain-form-endpoint").value).toBe("https://gbrain.example/mcp");
    type("brain-form-credential", SECRET);
    await settle();
    await click("brain-form-save");
    expect(callNames()).toContain("brain_add");
    expect(callNames()).toContain("brain_set_credential");
    expect(callNames().indexOf("brain_add")).toBeLessThan(callNames().indexOf("brain_set_credential"));
    expect(brainMock.brains[0]?.hasCredential).toBe(true);
    // Back on the list; the form (and its input) is gone and the secret is nowhere in the DOM.
    expect(q("brain-form")).toBeNull();
    expect(document.body.textContent).not.toContain(SECRET);
    expect(q("connectors-cred")?.textContent).toBe("Credential saved");
  });

  it("clears the input value even when saving the credential fails", async () => {
    await openModal();
    await click("connectors-add");
    await choose("brain-form-preset", "gbrain");
    type("brain-form-credential", SECRET);
    brainMock.brains = [];
    // Make set_credential fail by removing the brain right after add.
    const orig = brainMock.calls.push.bind(brainMock.calls);
    brainMock.calls.push = (...items) => {
      if (items.some((i) => i.name === "brain_set_credential")) brainMock.brains = [];
      return orig(...items);
    };
    await click("brain-form-save");
    expect(input("brain-form-credential").value).toBe("");
    expect(document.body.textContent).not.toContain(SECRET);
    expect(q("brain-form-error")).not.toBeNull();
  });

  it("no setBrainCredential call when the field is empty", async () => {
    await openModal();
    await click("connectors-add");
    await choose("brain-form-preset", "gbrain");
    await click("brain-form-save");
    expect(callNames()).toContain("brain_add");
    expect(callNames()).not.toContain("brain_set_credential");
  });

  it("credential_never_in_spied_calls", async () => {
    const spies = [vi.spyOn(console, "log"), vi.spyOn(console, "warn"), vi.spyOn(console, "error"), vi.spyOn(console, "info"), vi.spyOn(console, "debug")];
    const bus = vi.spyOn(uiBus, "trigger");
    await openModal();
    await click("connectors-add");
    await choose("brain-form-preset", "gbrain");
    type("brain-form-credential", SECRET);
    await click("brain-form-save");
    const seen = JSON.stringify([...spies.map((s) => s.mock.calls), bus.mock.calls, brainMock.calls]);
    expect(seen).not.toContain(SECRET);
  });

  it("the form exposes a password input and no way to read a credential back", async () => {
    seedBrains([{ name: "Notes", health: "connected", hasCredential: true }]);
    await openModal();
    await click("connectors-edit");
    expect(q("brain-form-cred-status")?.textContent).toBe("Credential saved");
    expect(q("brain-form-credential")).toBeNull();
    await click("brain-form-cred-replace");
    expect(input("brain-form-credential").type).toBe("password");
    expect(input("brain-form-credential").value).toBe("");
  });

  it("Clear removes the saved credential", async () => {
    seedBrains([{ name: "Notes", health: "connected", hasCredential: true }]);
    await openModal();
    await click("connectors-edit");
    await click("brain-form-cred-clear");
    expect(callNames()).toContain("brain_clear_credential");
    expect(q("brain-form-cred-status")?.textContent).toBe("No credential");
  });

  it("origin_edit_needs_confirmation", async () => {
    seedBrains([{ name: "Notes", health: "connected", hasCredential: true }]);
    await openModal();
    await click("connectors-edit");
    expect(q("brain-form-origin-warning")).toBeNull();
    type("brain-form-endpoint", "https://other.example/mcp");
    await settle();
    expect(q("brain-form-origin-warning")?.textContent).toContain("delete this brain's saved credential");
    expect(input("brain-form-save").hasAttribute("disabled")).toBe(true);
    input("brain-form-origin-confirm").click();
    await settle();
    expect(input("brain-form-save").hasAttribute("disabled")).toBe(false);
    await click("brain-form-save");
    expect(callNames()).toContain("brain_update");
  });

  it("path-only edit shows no warning", async () => {
    seedBrains([{ name: "Notes", health: "connected", hasCredential: true }]);
    await openModal();
    await click("connectors-edit");
    type("brain-form-endpoint", "https://notes.example/other-path");
    await settle();
    expect(q("brain-form-origin-warning")).toBeNull();
    expect(input("brain-form-save").hasAttribute("disabled")).toBe(false);
  });

  it("private network toggle is sent to add", async () => {
    await openModal();
    await click("connectors-add");
    type("brain-form-name", "Local");
    type("brain-form-endpoint", "http://localhost:8080/mcp");
    await settle();
    expect(input("brain-form-save").hasAttribute("disabled")).toBe(true);
    input("brain-form-private").click();
    await settle();
    await click("brain-form-save");
    expect(brainMock.brains[0]?.allowPrivateNetwork).toBe(true);
  });

  it("remove names the brain and the queued count, then discards", async () => {
    seedBrains([{ name: "Notes", health: "connected", hasCredential: true }]);
    const id = brainMock.brains[0]!.id;
    brainMock.queue = [
      { id: 1, brainId: id, clientRequestId: "a", tool: "remember", state: "pending", attempts: 0, lastError: null, createdAt: 0, preview: "p" },
      { id: 2, brainId: id, clientRequestId: "b", tool: "remember", state: "held", attempts: 0, lastError: null, createdAt: 0, preview: "p" },
    ];
    await openModal();
    await click("connectors-remove");
    const text = q("connectors-remove-confirm")!.textContent!;
    expect(text).toContain("Notes");
    expect(text).toContain("2 queued writes");
    await click("connectors-remove-yes");
    expect(brainMock.brains).toHaveLength(0);
    const rm = brainMock.calls.find((c) => c.name === "brain_remove");
    expect(rm?.args.confirmDiscardQueue).toBe(true);
  });

  it("Test connection shows the health label as text", async () => {
    seedBrains([{ name: "Notes", health: "disconnected", hasCredential: true }]);
    await openModal();
    await click("connectors-test");
    expect(q("connectors-test-result")?.textContent).toBe("Connected");
  });

  it("hostile brain name renders as text", async () => {
    seedBrains([{ name: "<img src=x onerror=window.__pwn=1>" }]);
    await openModal();
    expect(document.querySelectorAll("img")).toHaveLength(0);
    expect(q("connectors-name")?.textContent).toContain("<img");
  });
});

describe("stdio (local program) brains", () => {
  const stdioDraft = (over: Partial<BrainDraft> = {}): BrainDraft => ({
    ...emptyDraft(),
    name: "Local",
    transport: "stdio",
    command: "/usr/local/bin/my-mcp",
    argsText: "--vault\n/Users/x/v",
    envVar: "MY_BRAIN_TOKEN",
    ...over,
  });

  it("stdio_relative_command_invalid", () => {
    expect(validateForm(stdioDraft()).ok).toBe(true);
    for (const command of ["", "node", "./x", "bin/x", "~/x"]) {
      expect(validateForm(stdioDraft({ command })).errors.command, command).toBeTruthy();
    }
    expect(validateForm(stdioDraft({ command: "C:\\tools\\mcp.exe" })).ok).toBe(true);
  });

  it("validates arguments and the environment variable name", () => {
    expect(validateForm(stdioDraft({ argsText: Array.from({ length: 33 }, () => "a").join("\n") })).errors.args).toBeTruthy();
    expect(validateForm(stdioDraft({ argsText: "a".repeat(1025) })).errors.args).toBeTruthy();
    for (const envVar of ["", "path", "PATH", "HOME", "USER", "SHELL", "TMPDIR", "LD_PRELOAD", "LD_LIBRARY_PATH", "DYLD_X", "LATTICE_X", "1A", "A-B"]) {
      expect(validateForm(stdioDraft({ envVar })).errors.envVar, envVar).toBeTruthy();
    }
    // no credential needed: no variable needed
    expect(validateForm(stdioDraft({ auth: "none", envVar: "" })).ok).toBe(true);
    expect(validateForm(stdioDraft({ auth: "oauth" })).errors.transport).toBeTruthy();
  });

  it("stdio_draft_has_no_credential_field", () => {
    const nb = draftToNewBrain(stdioDraft());
    expect(nb.transport).toBe("stdio");
    expect(nb.endpoint).toBe("");
    expect(nb.stdio).toEqual({ command: "/usr/local/bin/my-mcp", args: ["--vault", "/Users/x/v"], credentialEnv: "MY_BRAIN_TOKEN" });
    expect(Object.keys(nb).some((k) => /credential|secret|token|password/i.test(k))).toBe(false);
    expect(Object.keys(stdioDraft()).some((k) => /credential|secret|token|password/i.test(k))).toBe(false);
    expect(draftToNewBrain(stdioDraft({ auth: "none" })).stdio?.credentialEnv).toBeNull();
  });

  it("form shows the stdio fields and the confirmation note, and adds through the mock confirmation", async () => {
    await openModal();
    await click("connectors-add");
    await choose("brain-form-transport", "stdio");
    expect(q("brain-form-endpoint")).toBeNull();
    expect(q("brain-form-private")).toBeNull();
    expect(q("brain-form-confirm-note")?.textContent).toContain("confirmation with the full command");
    type("brain-form-name", "Local");
    type("brain-form-command", "/usr/local/bin/my-mcp");
    type("brain-form-envvar", "MY_BRAIN_TOKEN");
    await settle();
    await click("brain-form-save");
    const add = brainMock.calls.find((c) => c.name === "brain_add");
    expect((add?.args.input as { stdio: unknown }).stdio).toMatchObject({ command: "/usr/local/bin/my-mcp", credentialEnv: "MY_BRAIN_TOKEN" });
    expect(brainMock.brains[0]?.transport).toBe("stdio");
  });

  it("a declined native confirmation stores nothing", async () => {
    brainMock.confirmStdio = false;
    await openModal();
    await click("connectors-add");
    await choose("brain-form-transport", "stdio");
    type("brain-form-name", "Local");
    type("brain-form-command", "/usr/local/bin/my-mcp");
    type("brain-form-envvar", "MY_BRAIN_TOKEN");
    await settle();
    await click("brain-form-save");
    expect(brainMock.brains).toHaveLength(0);
    expect(q("brain-form-error")).not.toBeNull();
  });

  it("stdio_edit_is_read_only", async () => {
    seedBrains([{ name: "Local", stdio: true, hasCredential: true }]);
    await openModal();
    await click("connectors-edit");
    expect(q("brain-form-command")).toBeNull();
    expect(q("brain-form-args")).toBeNull();
    expect(q("brain-form-endpoint")).toBeNull();
    expect(q("brain-form-command-text")?.tagName).toBe("P");
    expect(q("brain-form-command-note")?.textContent).toBe("To change the program, remove and re-add this brain.");
    expect(input("brain-form-transport").disabled).toBe(true);
    await click("brain-form-save");
    const upd = brainMock.calls.find((c) => c.name === "brain_update");
    expect(Object.keys(upd?.args.patch as object)).not.toContain("endpoint");
    expect(Object.keys(upd?.args.patch as object)).not.toContain("stdio");
  });

  it("stdio brains show a Local program badge in the list", async () => {
    seedBrains([{ name: "Local", stdio: true }, { name: "Remote" }]);
    await openModal();
    const badges = document.querySelectorAll('[data-testid="connectors-badge"]');
    expect(badges).toHaveLength(1);
    expect(badges[0]!.textContent).toBe("Local program");
    expect(badges[0]!.closest("li")?.textContent).toContain("Local");
  });
});

describe("OAuth sign-in in the brain form", () => {
  async function openOAuthEdit() {
    seedBrains([{ name: "Oauthy", health: "authRequired", hasCredential: false }]);
    brainMock.brains[0]!.auth = "oauth";
    brainMock.oauthAutoComplete = false;
    await openModal();
    await click("connectors-edit");
    await settle();
    return brainMock.brains[0]!.id;
  }
  const auth = async (brainId: string, phase: string) => {
    const { emitEvent } = await import("../../../testing/mock-ipc");
    await emitEvent("brain:auth", { brainId, phase });
    await settle();
  };

  it("oauth_form_has_no_credential_input", async () => {
    await openOAuthEdit();
    expect((q("brain-form-auth") as HTMLSelectElement).value).toBe("oauth");
    expect(q("brain-form-credential")).toBeNull();
    expect(document.querySelector('input[type="password"]')).toBeNull();
  });

  it("sign_in_uses_saved_brain_id", async () => {
    const id = await openOAuthEdit();
    await click("brain-form-signin");
    const call = brainMock.calls.find((c) => c.name === "brain_oauth_begin");
    expect(call?.args).toEqual({ brainId: id });
  });

  it("auth_phase_events_render_text", async () => {
    const id = await openOAuthEdit();
    const expected: Array<[string, string]> = [
      ["started", "Starting sign-in"],
      ["waiting", "Waiting for browser"],
      ["failed", "Sign-in failed"],
      ["cancelled", "Cancelled"],
      ["success", "Signed in"],
    ];
    for (const [phase, label] of expected) {
      await auth(id, phase);
      expect(q("brain-form-auth-phase")?.textContent).toBe(label);
    }
    // Another brain's events never show here.
    await auth("someone-else", "failed");
    expect(q("brain-form-auth-phase")?.textContent).toBe("Signed in");
    expect(q("brain-form-signout")).not.toBeNull();
  });

  it("cancel_calls_cancel_oauth", async () => {
    const id = await openOAuthEdit();
    await auth(id, "waiting");
    await click("brain-form-cancel-signin");
    const call = brainMock.calls.find((c) => c.name === "brain_oauth_cancel");
    expect(call?.args).toEqual({ brainId: id });
  });

  it("sign out clears the credential", async () => {
    const id = await openOAuthEdit();
    await auth(id, "success");
    await click("brain-form-signout");
    expect(brainMock.calls.find((c) => c.name === "brain_clear_credential")?.args).toEqual({ brainId: id });
    expect(q("brain-form-signin")).not.toBeNull();
  });
});
