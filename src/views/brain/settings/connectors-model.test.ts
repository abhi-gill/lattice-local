import { describe, expect, it } from "vitest";
import {
  describeError,
  draftFromPreset,
  draftToNewBrain,
  emptyDraft,
  endpointChangesOrigin,
  originOf,
  validateForm,
  type BrainDraft,
} from "./connectors-model";

const good = (over: Partial<BrainDraft> = {}): BrainDraft => ({ ...emptyDraft(), name: "Notes", endpoint: "https://notes.example/mcp", ...over });

describe("originOf / endpointChangesOrigin", () => {
  it("makes default ports explicit and lowercases", () => {
    expect(originOf("HTTPS://Host.Example/a")).toBe("https://host.example:443");
    expect(originOf("http://h.example")).toBe("http://h.example:80");
  });
  it("path_change_keeps_origin", () => {
    expect(endpointChangesOrigin("https://a.example/x", "https://a.example/y?q=1")).toBe(false);
  });
  it("port_change_changes_origin", () => {
    expect(endpointChangesOrigin("https://a.example", "https://a.example:8443")).toBe(true);
  });
  it("scheme change changes origin", () => {
    expect(endpointChangesOrigin("http://localhost", "https://localhost")).toBe(true);
  });
  it("uppercase host is the same origin; explicit default port too", () => {
    expect(endpointChangesOrigin("https://A.Example/x", "https://a.example:443/x")).toBe(false);
  });
  it("host change changes origin", () => {
    expect(endpointChangesOrigin("https://a.example", "https://b.example")).toBe(true);
  });
});

describe("validateForm", () => {
  it("accepts a good draft", () => expect(validateForm(good()).ok).toBe(true));
  it("rejects empty and over-long names, and control characters", () => {
    expect(validateForm(good({ name: " " })).errors.name).toBeTruthy();
    expect(validateForm(good({ name: "x".repeat(81) })).errors.name).toBeTruthy();
    expect(validateForm(good({ name: "a\u0007b" })).errors.name).toBeTruthy();
  });
  it("rejects unparsable endpoint and userinfo", () => {
    expect(validateForm(good({ endpoint: "nope" })).errors.endpoint).toBeTruthy();
    expect(validateForm(good({ endpoint: "https://u:p@h.example" })).errors.endpoint).toBeTruthy();
  });
  it("http only for localhost with the private network box", () => {
    expect(validateForm(good({ endpoint: "http://localhost:8080" })).ok).toBe(false);
    expect(validateForm(good({ endpoint: "http://localhost:8080", allowPrivateNetwork: true })).ok).toBe(true);
    expect(validateForm(good({ endpoint: "http://remote.example", allowPrivateNetwork: true })).ok).toBe(false);
  });
  it("requires a scope; a stdio draft needs a program path", () => {
    expect(validateForm(good({ scopes: [] })).errors.scopes).toBeTruthy();
    expect(validateForm(good({ transport: "stdio" })).errors.command).toBeTruthy();
    expect(validateForm(good({ transport: "stdio", auth: "oauth", command: "/bin/x" })).errors.transport).toBeTruthy();
  });
  it("rejects non-http schemes", () => {
    expect(validateForm(good({ endpoint: "ftp://h.example" })).ok).toBe(false);
  });
});

describe("describeError", () => {
  it("maps codes to fixed sentences and never echoes server text", () => {
    const m = describeError("[brain/endpoint_blocked] secret-server-detail");
    expect(m).toContain("not allowed");
    expect(m).not.toContain("secret-server-detail");
    expect(describeError(new Error("[brain/invalid] x"))).toContain("not valid");
    expect(describeError("[brain/unknown] x")).toContain("no longer exists");
    expect(describeError("garbage with token-abc")).not.toContain("token-abc");
  });
});

describe("drafts", () => {
  it("draftFromPreset copies preset fields", () => {
    const d = draftFromPreset({ id: "gbrain", name: "gbrain", endpoint: "https://g.example/mcp", auth: "bearer", scopes: ["read", "write"], slotMap: {} });
    expect(d.presetId).toBe("gbrain");
    expect(d.scopes).toEqual(["read", "write"]);
  });
  it("draft_has_no_credential_field", () => {
    expect(Object.keys(emptyDraft()).some((k) => /credential|secret|token|password/i.test(k))).toBe(false);
    const nb = draftToNewBrain(good());
    expect(Object.keys(nb).some((k) => /credential|secret|token|password/i.test(k))).toBe(false);
    expect(nb.stdio).toBeNull();
  });
});
