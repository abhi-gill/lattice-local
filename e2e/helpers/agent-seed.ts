// Playwright-side seeding for the SYNTHETIC agent vault (deliberately does not import from src/).
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

export interface SeedFile {
  path: string;
  text: string;
}
export interface AgentSeedOpts {
  manifests?: "empty" | "malformed";
  jobs?: "all-null";
}

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const vaultDir = path.join(root, "fixtures/agent-vault");
const variantDir = path.join(root, "fixtures/agent-vault-variants");

function walk(dir: string, rel: string, out: SeedFile[]): void {
  for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
    const r = rel ? `${rel}/${e.name}` : e.name;
    if (e.isDirectory()) walk(path.join(dir, e.name), r, out);
    else if (e.isFile()) out.push({ path: r, text: fs.readFileSync(path.join(dir, e.name), "utf8") });
  }
}

export function agentSeed(opts: AgentSeedOpts = {}): SeedFile[] {
  const files: SeedFile[] = [];
  walk(vaultDir, "", files);
  const swap = (p: string, variant: string) => {
    const text = fs.readFileSync(path.join(variantDir, variant), "utf8");
    const f = files.find((x) => x.path === p);
    if (f) f.text = text;
    else files.push({ path: p, text });
  };
  if (opts.manifests) swap("_System/Runs/manifests.json", `manifests-${opts.manifests}.json`);
  if (opts.jobs) swap("_System/jobs.json", `jobs-${opts.jobs}.json`);
  return files.sort((a, b) => a.path.localeCompare(b.path));
}
