#!/usr/bin/env node
'use strict';
// Fetch the four CURATED, HASH-PINNED real Obsidian plugins into a GITIGNORED
// dir for the Phase 5 plugin-compat tests. The real artifacts are confidential
// third-party code and are NEVER committed (threat T-05-03-2); only the pinned
// sha256 of each main.js lives in the repo (05-LOCKED-DECISIONS D-12).
//
// Integrity (threat T-05-03-1, D-12 strict hash pin): every main.js is
// re-hashed against its pin and FAILS CLOSED on mismatch — non-zero exit, and
// the bytes are never written to the output dir (verify happens in memory
// before any write). A different plugin release (different sha) is "unverified
// — not loaded"; there is no auto-update of plugin code.
//
// Usage:
//   node scripts/fetch-plugin-fixtures.mjs
//       download pinned GitHub release assets over the network.
//   node scripts/fetch-plugin-fixtures.mjs --from-vault <plugins-dir>
//       copy from a local <plugins-dir>/<id>/ instead of downloading, re-hashing
//       identically. Point this at the owner's installed copies or a COPY of the
//       vault's .obsidian/plugins — NEVER the live confidential vault.
//   node scripts/fetch-plugin-fixtures.mjs --self-check
//       offline proof that the hash gate fails closed (no network, no writes).
//
// Never prints plugin bytes; prints one OK/MISMATCH line per plugin.

import { createHash } from 'node:crypto';
import { fileURLToPath } from 'node:url';
import { dirname, join, resolve } from 'node:path';
import {
  mkdirSync,
  rmSync,
  writeFileSync,
  readFileSync,
  existsSync,
} from 'node:fs';

const HERE = dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = resolve(HERE, '..');
const OUT_ROOT = join(REPO_ROOT, 'fixtures', 'plugins', 'real');

// Curated set — versions + full main.js sha256 pins from D-12 (and 05-RESEARCH
// "Artifacts examined"). Tags follow the Obsidian convention (no "v" prefix).
const CURATED = [
  {
    id: 'data-files-editor',
    repo: 'zuktol/obsidian-data-files-editor',
    tag: '1.4.0',
    sha256: 'e30cf8dfb7a667ecbddce6e91e9da1d088b2f1b92b79920b74d25e7153acaca4',
  },
  {
    id: 'obsidian-git',
    repo: 'vinzent03/obsidian-git',
    tag: '2.41.1',
    sha256: '5cf57c38e2ababa0dea270c73961f93eacba74799588d35f1053014f91f4ed9d',
  },
  {
    id: 'obsidian-icon-folder',
    repo: 'florianwoelki/obsidian-iconize',
    tag: '2.14.7',
    sha256: 'b68bcfd318d678892f671736e54396fd72414180736e58f164fb17a3f72a22e1',
  },
  {
    id: 'project-manager',
    repo: 'dotpm/obsidian-pm',
    tag: '2.5.2',
    sha256: '01923b1167cb6ddef60700b6f481a4dcdac16bb9884681b14d2fffcf096e69e0',
  },
];

// Supporting files fetched alongside main.js (NOT hash-gated — D-12 pins only
// main.js). styles.css is optional; a 404/missing copy is tolerated.
const MAIN = 'main.js';
const SUPPORTING = ['manifest.json', 'styles.css'];

function sha256(buf) {
  return createHash('sha256').update(buf).digest('hex');
}

// The fail-closed gate. Throws on mismatch; callers must not write bytes that
// have not passed this check.
function verifyBytes(id, bytes, expected) {
  const actual = sha256(bytes);
  if (actual !== expected) {
    throw new Error(
      `MISMATCH ${id}/${MAIN}: sha256 ${actual} != pinned ${expected}`,
    );
  }
  return actual;
}

function releaseUrl(repo, tag, file) {
  return `https://github.com/${repo}/releases/download/${tag}/${file}`;
}

async function download(url) {
  const res = await fetch(url, { redirect: 'follow' });
  if (!res.ok) {
    const err = new Error(`HTTP ${res.status} for ${url}`);
    err.status = res.status;
    throw err;
  }
  return Buffer.from(await res.arrayBuffer());
}

async function getMain(plugin, fromVault) {
  if (fromVault) {
    const p = join(fromVault, plugin.id, MAIN);
    if (!existsSync(p)) {
      throw new Error(`missing ${plugin.id}/${MAIN} under ${fromVault}`);
    }
    return readFileSync(p);
  }
  return download(releaseUrl(plugin.repo, plugin.tag, MAIN));
}

async function getSupporting(plugin, fromVault, file) {
  try {
    if (fromVault) {
      const p = join(fromVault, plugin.id, file);
      return existsSync(p) ? readFileSync(p) : null;
    }
    return await download(releaseUrl(plugin.repo, plugin.tag, file));
  } catch (e) {
    if (e.status === 404) return null;
    if (file === 'styles.css') return null; // optional everywhere
    throw e;
  }
}

async function fetchOne(plugin, fromVault) {
  const dest = join(OUT_ROOT, plugin.id);
  // Clear any stale output so a failed run never leaves partial/old bytes.
  rmSync(dest, { recursive: true, force: true });

  // 1) Get main.js and VERIFY IN MEMORY before any write (fail-closed).
  const mainBytes = await getMain(plugin, fromVault);
  verifyBytes(plugin.id, mainBytes, plugin.sha256); // throws on mismatch

  // 2) Only now create the dir and write the verified bytes.
  mkdirSync(dest, { recursive: true });
  writeFileSync(join(dest, MAIN), mainBytes);

  // 3) Supporting files (not hash-gated); best-effort.
  for (const file of SUPPORTING) {
    const bytes = await getSupporting(plugin, fromVault, file);
    if (bytes) writeFileSync(join(dest, file), bytes);
  }

  console.log(`OK    ${plugin.id} (${plugin.tag}) -> fixtures/plugins/real/${plugin.id}/`);
}

// Offline proof that the gate fails closed — no network, no writes.
function selfCheck() {
  const pin = CURATED[0].sha256;
  const tampered = Buffer.from('tampered plugin bytes');
  let threw = false;
  try {
    verifyBytes('self-check', tampered, pin);
  } catch {
    threw = true;
  }
  if (!threw) {
    console.error('SELF-CHECK FAILED: tampered bytes were accepted');
    process.exit(1);
  }
  // And the happy path: bytes hashed against their own digest must pass.
  const good = Buffer.from('good bytes');
  verifyBytes('self-check', good, sha256(good));
  console.log('SELF-CHECK OK: hash gate rejects tampered bytes and no file is written on mismatch');
}

async function main() {
  const args = process.argv.slice(2);
  if (args.includes('--self-check')) {
    selfCheck();
    return;
  }
  const vi = args.indexOf('--from-vault');
  let fromVault = null;
  if (vi !== -1) {
    fromVault = args[vi + 1];
    if (!fromVault) throw new Error('--from-vault requires a <plugins-dir> path');
    fromVault = resolve(fromVault);
  }

  mkdirSync(OUT_ROOT, { recursive: true });
  let failures = 0;
  for (const plugin of CURATED) {
    try {
      await fetchOne(plugin, fromVault);
    } catch (e) {
      failures += 1;
      // Ensure nothing bad is left behind on failure.
      rmSync(join(OUT_ROOT, plugin.id), { recursive: true, force: true });
      console.error(`FAIL  ${plugin.id}: ${e.message}`);
    }
  }
  if (failures > 0) {
    console.error(`${failures}/${CURATED.length} plugin(s) failed verification — fail closed.`);
    process.exit(1);
  }
  console.log(`All ${CURATED.length} curated plugins verified against their D-12 sha256 pins.`);
}

main().catch((e) => {
  console.error(e.message);
  process.exit(1);
});
