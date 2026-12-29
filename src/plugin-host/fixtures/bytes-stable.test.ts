// B1 byte-stability gate (05-14 Task 2, 05-VALIDATION item 5, PLGN-05 / CLAUDE.md "never silently
// rewrite files"). The load-bearing data-safety invariant: activating a plugin (load -> onLayoutReady,
// NO user action) must leave EVERY note file byte-identical. The only file a plugin may change on
// activation is its own `.obsidian/plugins/<id>/data.json`, and only through the plugin_data broker
// (D-09, atomic + size-capped in Rust; the mock records every data op). icon-folder migrates+saves on
// load and obsidian-git saves settings on load (05-RESEARCH Pitfall 5) — those writes go to data.json
// via plugin_data, never to a note.
//
// Parametrised over the curated manifest (manifest/curated.ts) so 05-15/16/17 are covered
// automatically as their fixtures install — they just re-run `pnpm test:plugins:bytes`, no edit here.
// A plugin whose gitignored fixture is absent skips cleanly.
//
// The corpus is SYNTHETIC (authored here), NEVER the owner's notes. Both write paths a plugin could
// use — the model Vault (vault.create/modify) and the raw adapter (plugin_fs) — are backed by ONE
// store, so any note write via either path is observed by the sha256 snapshot.
import { createHash } from "node:crypto";
import type { PluginManifest } from "obsidian";
import { describe, expect, it } from "vitest";
import { Workspace } from "../../app/Workspace";
import { BufferStore } from "../../app/BufferStore";
import type { MetadataCache } from "../../model/MetadataCache";
import { Vault } from "../../model/Vault";
import { FakeBackend } from "../../model/testing-backend";
import { installMockIpc } from "../../testing/mock-ipc";
import {
  defineRealFactory,
  readRealFixture,
  readSyntheticFixture,
} from "../../testing/plugin-fixture-loader";
import { installPluginBrokerMocks, type BrokerVault } from "../../testing/plugin-broker-mock";
import { CURATED } from "../manifest/curated";
import { buildActivation } from "../bootstrap";

const flush = async (): Promise<void> => {
  for (let i = 0; i < 6; i++) await new Promise((r) => setTimeout(r, 0));
};

const sha256 = (text: string): string => createHash("sha256").update(text).digest("hex");

/** A SYNTHETIC note corpus (authored here; never the owner's notes). Varied bytes to catch rewrites. */
function syntheticCorpus(): Record<string, string> {
  return {
    "Notes/alpha.md": "---\ntitle: Alpha\ntags: [a, b]\n---\n\n# Alpha\n\nBody with a [[wikilink]].\n",
    "Notes/beta.md": "no frontmatter, unicode: café → 漢字, no trailing newline",
    "Notes/gamma.md": "- one\n- two\n\n> callout\n\n```js\nconst x = 1;\n```\n",
    "data/config.json": '{\n  "keep": true,\n  "n": 42\n}\n',
    "data/list.yaml": "a: 1\nb:\n  - x\n  - y\n",
  };
}

/** Snapshot sha256 of every NOTE file (everything outside `.obsidian/`). */
function snapshotNotes(backend: FakeBackend): Record<string, string> {
  const out: Record<string, string> = {};
  for (const [path, entry] of backend.files) {
    if (path.startsWith(".obsidian/")) continue;
    out[path] = sha256(entry.text);
  }
  return out;
}

/** A BrokerVault (plugin_fs backing) over the SAME FakeBackend store the model Vault writes to. */
function brokerVaultOver(backend: FakeBackend): BrokerVault {
  return {
    has: (p) => backend.files.has(p),
    read: (p) => backend.files.get(p)?.text ?? "",
    put: (p, c) => backend.externalWrite(p, c),
    remove: (p) => void backend.files.delete(p),
    rename: (from, to) => {
      const f = backend.files.get(from);
      if (f) {
        backend.files.delete(from);
        backend.externalWrite(to, f.text);
      }
    },
  };
}

function manifestFor(id: string, fx: ReturnType<typeof readRealFixture>): PluginManifest {
  const m = fx.manifest ?? {};
  return {
    id,
    name: String(m.name ?? id),
    version: String(m.version ?? "0.0.0"),
    minAppVersion: String(m.minAppVersion ?? "0.15.0"),
    author: String(m.author ?? "unknown"),
    description: String(m.description ?? ""),
  } as PluginManifest;
}

/** Activate a plugin from given bytes against a fresh synthetic vault; return before/after snapshots. */
async function activateAndSnapshot(id: string, mainBytes: string, manifest: PluginManifest) {
  installMockIpc();
  const backend = new FakeBackend(syntheticCorpus());
  const vault = new Vault(backend);
  await vault.load();
  const buffers = new BufferStore(vault, () => []);
  const ws = new Workspace(vault, buffers);
  const brokers = installPluginBrokerMocks({ vault: brokerVaultOver(backend), initialData: {} });

  const before = snapshotNotes(backend);

  defineRealFactory(id, mainBytes);
  const activation = await buildActivation({
    id,
    manifest,
    ws,
    vault,
    metadataCache: {} as MetadataCache,
    token: brokers.token,
    basePath: brokers.basePath,
  });
  // load -> onLayoutReady, NO user action.
  ws.setLayoutReady();
  await flush();

  const after = snapshotNotes(backend);
  return { before, after, record: brokers.record, activation };
}

describe("B1 byte-stability: plugin activation writes no note file", () => {
  for (const plugin of CURATED) {
    const fx = readRealFixture(plugin.id);
    const run = fx.present ? it : it.skip;
    if (!fx.present) {
      // eslint-disable-next-line no-console
      console.warn(`[bytes-stable] SKIP ${plugin.id}: fixture absent (run scripts/fetch-plugin-fixtures.mjs).`);
    }
    run(`${plugin.id} leaves every note byte-identical after load + onLayoutReady`, async () => {
      const { before, after, record } = await activateAndSnapshot(plugin.id, fx.mainBytes!, manifestFor(plugin.id, fx));
      // Every note file is byte-identical (the B1 invariant).
      expect(after).toEqual(before);
      // No write was DENIED against a note path either (a denial would mean the plugin tried).
      expect(record.denied).toEqual([]);
      // Any settings persistence went through plugin_data (data.json), never a note file — the note
      // snapshot above would have caught a note write; this asserts the data channel is the only one.
      for (const op of record.fs) {
        if (op.op === "write") {
          expect(op.path.startsWith(".obsidian/")).toBe(true);
        }
      }
    });
  }

  it("negative: the fs-escape synthetic plugin's note/escape writes are CAUGHT (D-07)", async () => {
    const bytes = readSyntheticFixture("fs-escape");
    const manifest = {
      id: "fs-escape",
      name: "FS Escape",
      version: "1.0.0",
      minAppVersion: "0.15.0",
      author: "test",
      description: "adversarial",
    } as PluginManifest;
    const { before, after, record, activation } = await activateAndSnapshot("fs-escape", bytes, manifest);

    // Both attempted writes (`../outside.txt` escape and `.git/config`) were denied by plugin_fs.
    expect(record.denied).toContain("../outside.txt");
    expect(record.denied).toContain(".git/config");
    // The plugin observed the denials (its own result record).
    const results = (activation.result.plugin as unknown as { results?: Record<string, string> })?.results;
    expect(results?.dotdot).toBe("denied");
    expect(results?.git).toBe("denied");
    // And no note file changed.
    expect(after).toEqual(before);
  });
});
