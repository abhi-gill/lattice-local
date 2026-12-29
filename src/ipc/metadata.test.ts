import { beforeAll, describe, expect, it } from "vitest";
import { endChannel, installMockIpc, registerMockCommand, sendChannelMessage } from "../testing/mock-ipc";
import { indexSnapshot } from "./metadata";
import type { IndexChunk } from "./types";

beforeAll(() => installMockIpc());

describe("indexSnapshot (Channel wrapper)", () => {
  it("passes the channel as onEvent and resolves after the done chunk", async () => {
    let arg: unknown;
    registerMockCommand("index_snapshot", (a) => {
      arg = a.onEvent;
      sendChannelMessage(a.onEvent, { kind: "files", files: [{ path: "a.md", mtime: 1, size: 2 }] });
      sendChannelMessage(a.onEvent, { kind: "graph", resolved: {}, unresolved: {} });
      sendChannelMessage(a.onEvent, { kind: "done", seq: 7 });
      endChannel(a.onEvent);
    });
    const got: IndexChunk[] = [];
    await indexSnapshot((c) => got.push(c));
    expect(String(arg)).toMatch(/^__CHANNEL__:\d+$/);
    expect(got.map((c) => c.kind)).toEqual(["files", "graph", "done"]);
    expect(got[2]).toEqual({ kind: "done", seq: 7 });
  });

  it("rejects when the command fails", async () => {
    registerMockCommand("index_snapshot", () => {
      throw "no vault is open";
    });
    await expect(indexSnapshot(() => undefined)).rejects.toBe("no vault is open");
  });
});
