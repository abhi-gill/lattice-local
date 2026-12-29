import { describe, it, expect, vi } from "vitest";

const invoke = vi.fn();
vi.mock("@tauri-apps/api/core", () => ({ invoke: (...a: unknown[]) => invoke(...a) }));

import { openExternal } from "./index";

describe("openExternal wrapper", () => {
  it("calls open_external with the url", async () => {
    invoke.mockResolvedValue(undefined);
    await openExternal("https://example.com");
    expect(invoke).toHaveBeenCalledWith("open_external", { url: "https://example.com" });
  });
});
