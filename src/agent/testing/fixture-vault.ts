// Test-only (node fs): loads the SYNTHETIC agent-vault fixture. Never import from production code.
import { readFileSync, readdirSync } from "node:fs";
import { join, resolve } from "node:path";
import { memoryIO, type AgentIO } from "../io";

export interface FixtureOpts {
  manifests?: "empty" | "malformed" | "external";
  /** Add the `_System/Runs/external/*.jsonl` files from fixtures/agent-vault-variants/external/. */
  externalRuns?: boolean;
  jobs?: "all-null";
}

const dec = new TextDecoder();
const root = resolve(__dirname, "../../..");
const vaultDir = join(root, "fixtures/agent-vault");
const variantDir = join(root, "fixtures/agent-vault-variants");

function walk(dir: string, rel: string, out: Record<string, string>): void {
  for (const e of readdirSync(dir, { withFileTypes: true })) {
    const r = rel ? `${rel}/${e.name}` : e.name;
    if (e.isDirectory()) walk(join(dir, e.name), r, out);
    else if (e.isFile()) out[r] = dec.decode(readFileSync(join(dir, e.name)));
  }
}

export function loadAgentFixture(opts: FixtureOpts = {}): Record<string, string> {
  const files: Record<string, string> = {};
  walk(vaultDir, "", files);
  if (opts.manifests) {
    files["_System/Runs/manifests.json"] = dec.decode(readFileSync(join(variantDir, `manifests-${opts.manifests}.json`)));
  }
  if (opts.externalRuns) {
    const dir = join(variantDir, "external");
    for (const e of readdirSync(dir, { withFileTypes: true })) {
      if (e.isFile()) files[`_System/Runs/external/${e.name}`] = dec.decode(readFileSync(join(dir, e.name)));
    }
  }
  if (opts.jobs) {
    files["_System/jobs.json"] = dec.decode(readFileSync(join(variantDir, `jobs-${opts.jobs}.json`)));
  }
  return files;
}

export function fixtureIO(opts: FixtureOpts = {}): AgentIO {
  return memoryIO(loadAgentFixture(opts));
}
