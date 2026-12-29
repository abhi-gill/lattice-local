import { beforeAll, beforeEach, describe, expect, it } from "vitest";
import { installMockIpc } from "../testing/mock-ipc";
import { memoryVault } from "../testing/mocks/vault-basic";
import { resetMockHistory, setMockHistoryVault, setMockNow } from "../testing/mocks/history";
import { listHistory, readHistory, snapshotNow } from "./history";
import { readNote, writeNote } from "./vault";

beforeAll(() => installMockIpc());

const T0 = 1_700_000_000_000;
const FIVE_MIN = 5 * 60 * 1000;

async function save(path: string, text: string): Promise<void> {
  const cur = await readNote(path);
  await writeNote(path, text, cur.sha256);
}

beforeEach(() => {
  resetMockHistory();
  setMockNow(T0);
  memoryVault.seed("h.md", "v0");
});

describe("history wrappers", () => {
  it("two saves within 5 minutes yield one snapshot of the previous content", async () => {
    await save("h.md", "v1");
    setMockNow(T0 + FIVE_MIN - 1);
    await save("h.md", "v2");
    const l = await listHistory("h.md");
    expect(l).toHaveLength(1);
    expect(await readHistory(l[0].id)).toBe("v0");
  });

  it("a save after 5 minutes yields a second snapshot, newest first", async () => {
    await save("h.md", "v1");
    setMockNow(T0 + FIVE_MIN);
    await save("h.md", "v2");
    const l = await listHistory("h.md");
    expect(l).toHaveLength(2);
    expect(l[0].ts).toBeGreaterThan(l[1].ts);
    expect(await readHistory(l[0].id)).toBe("v1");
    expect(l[0].size).toBe(2);
  });

  it("restore readback equals the original bytes including BOM and CRLF", async () => {
    const original = "﻿a\r\nb \u{1F600}\r\n";
    memoryVault.seed("bom.md", original);
    await save("bom.md", "changed");
    const l = await listHistory("bom.md");
    expect(await readHistory(l[0].id)).toBe(original);
  });

  it("snapshotNow ignores the throttle and dedupes identical content", async () => {
    await save("h.md", "v1");
    expect(await snapshotNow("h.md")).toBe(true);
    expect(await snapshotNow("h.md")).toBe(false);
    expect(await listHistory("h.md")).toHaveLength(2);
  });

  it("non-note files and unchanged saves create no snapshots", async () => {
    memoryVault.seed("t.txt", "a");
    await save("t.txt", "b");
    expect(await listHistory("t.txt")).toEqual([]);
    await save("h.md", "v0");
    expect(await listHistory("h.md")).toEqual([]);
  });

  it("snapshots older than 7 days are swept", async () => {
    await save("h.md", "v1");
    setMockNow(T0 + 7 * 24 * 60 * 60 * 1000 + 1);
    expect(await listHistory("h.md")).toEqual([]);
  });

  it("reading a snapshot of another vault fails", async () => {
    await save("h.md", "v1");
    const id = (await listHistory("h.md"))[0].id;
    setMockHistoryVault("othervault000002");
    await expect(readHistory(id)).rejects.toMatch(/not found/);
    expect(await listHistory("h.md")).toEqual([]);
  });

  it("rejects escaping paths", async () => {
    await expect(listHistory("../x.md")).rejects.toBe("path escapes vault");
  });
});
