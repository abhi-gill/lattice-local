import { describe, expect, it } from "vitest";
// The editor's OWN CodeMirror/Lezer imports (same specifiers src/editor/extensions.ts uses).
// Identity with THESE is the load-bearing correctness property (Pitfall 2): two copies of
// @codemirror/state silently break registerEditorExtension / instanceof.
import { EditorState, StateField } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import * as cmStateStar from "@codemirror/state";
import { UnsupportedApiError } from "../obsidian-shim/unsupported";
import { createNodePolyfills, electronShim } from "./builtins";
import { requireFor, type PluginRuntime } from "./resolver";

const OBSIDIAN_SENTINEL = { __obsidian: true };

function makeRuntime(): PluginRuntime {
  return {
    obsidian: () => OBSIDIAN_SENTINEL,
    nodePolyfill: createNodePolyfills(),
    electronShim,
  };
}

describe("require resolver", () => {
  it("returns the editor's OWN @codemirror/state module (identity), not a second copy", () => {
    const req = requireFor("p1", makeRuntime());
    const resolved = req("@codemirror/state") as typeof cmStateStar;
    // Whole-module identity and per-export identity both hold.
    expect(resolved).toBe(cmStateStar);
    expect(resolved.EditorState).toBe(EditorState);
    expect(resolved.StateField).toBe(StateField);
  });

  it("returns the editor's OWN EditorView (identity)", () => {
    const req = requireFor("p1", makeRuntime());
    const resolved = req("@codemirror/view") as { EditorView: typeof EditorView };
    expect(resolved.EditorView).toBe(EditorView);
  });

  it("resolves 'obsidian' to the shim handed in by the runtime", () => {
    const req = requireFor("p1", makeRuntime());
    expect(req("obsidian")).toBe(OBSIDIAN_SENTINEL);
  });

  it("resolves a @lezer package present in the SHARED map", () => {
    const req = requireFor("p1", makeRuntime());
    expect(req("@lezer/common")).toBeTypeOf("object");
  });

  it("strips node: so 'node:path' and 'path' resolve to the SAME polyfill handle", () => {
    const req = requireFor("p1", makeRuntime());
    expect(req("node:path")).toBe(req("path"));
  });

  it("a node builtin returns a loud stub (any access throws, never silent)", () => {
    const req = requireFor("p1", makeRuntime());
    const fs = req("fs") as Record<string, unknown>;
    expect(() => fs.readFileSync).toThrow(/not available yet/);
  });

  it("'electron' resolves to a loud shim, not undefined", () => {
    const req = requireFor("p1", makeRuntime());
    const electron = req("electron") as Record<string, unknown>;
    expect(() => electron.shell).toThrow(UnsupportedApiError);
  });

  it("a @codemirror/* package NOT in the SHARED map throws UnsupportedApiError (never silent)", () => {
    const req = requireFor("p1", makeRuntime());
    expect(() => req("@codemirror/collab")).toThrow(UnsupportedApiError);
  });

  it("an unknown module throws Cannot find module", () => {
    const req = requireFor("p1", makeRuntime());
    expect(() => req("left-pad")).toThrow(/Cannot find module 'left-pad'/);
  });
});
