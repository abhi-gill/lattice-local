import { describe, expect, it } from "vitest";
import { FakeBackend } from "../model/testing-backend";
import { registerEditorCommands } from "./editor-commands";
import { lpCompartment } from "../editor/extensions";
import { createServices } from "./services";
import { MarkdownViewModel } from "./Workspace";
import { EditorView } from "@codemirror/view";

describe("editor:toggle-source-mode", () => {
  it("is unavailable without an active markdown leaf", async () => {
    const services = createServices(new FakeBackend({ "a.md": "# a\n" }));
    registerEditorCommands(services);
    expect(services.commands.listAvailableCommands().map((c) => c.id)).not.toContain("editor:toggle-source-mode");
  });

  it("switches the leaf between live and source without touching the document", async () => {
    const services = createServices(new FakeBackend({ "a.md": "# a\n" }));
    await services.vault.load();
    registerEditorCommands(services);
    const leaf = await services.workspace.openFile(services.vault.getFileByPath("a.md")!);
    const model = leaf.view as MarkdownViewModel;
    const view = new EditorView({ state: model.entry.state, parent: document.createElement("div") });
    model.entry.view = view;
    expect(model.mode).toBe("live");
    expect((lpCompartment.get(view.state) as unknown[]).length).toBeGreaterThan(0);
    expect(services.commands.executeCommandById("editor:toggle-source-mode")).toBe(true);
    expect(model.mode).toBe("source");
    expect(lpCompartment.get(view.state)).toEqual([]);
    expect(view.state.doc.toString()).toBe("# a\n");
    services.commands.executeCommandById("editor:toggle-source-mode");
    expect(model.mode).toBe("live");
    view.destroy();
  });
});
