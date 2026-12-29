import { describe, it, expect } from "vitest";

describe("open_external mock allowlist (mirrors Rust)", () => {
  it("records http/https/mailto and rejects everything else", async () => {
    const { installMockIpc } = await import("./mock-ipc");
    const { externalOpens, resetExternalOpens } = await import("./mocks/external");
    const ipc = await import("../ipc");
    installMockIpc();
    resetExternalOpens();
    await ipc.openExternal("https://example.com/a?b=1");
    await ipc.openExternal("HTTP://example.com");
    await ipc.openExternal("mailto:a@b.c");
    expect(externalOpens).toEqual(["https://example.com/a?b=1", "HTTP://example.com", "mailto:a@b.c"]);
    for (const bad of ["file:///etc/passwd", "javascript:alert(1)", "data:text/html,x", "ftp://x", "", " https://a.com", "https://a.com/\n", "https://a.com/" + "a".repeat(2100)]) {
      await expect(ipc.openExternal(bad)).rejects.toBe("link scheme not allowed");
    }
    expect(externalOpens).toHaveLength(3);
  });
});
