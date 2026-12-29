#!/usr/bin/env node
// latest.json generator for the update-loop E2E scenarios (plan 00-10).
// generate(scenario, artifacts) is pure; the CLI reads <workdir>/artifacts/index.json.
//
// artifacts = { target, v1, v2, wrong, tampered }, each { url, signature } (v1 = 0.0.1, v2 = 0.0.2,
// legacy = 0.0.1 tarball re-signed without a signed version, wrong = 0.0.2 tarball signed with a different key, tampered = v2 signature + url of a byte-flipped tarball).
import { readFileSync, writeFileSync, mkdirSync } from 'node:fs';
import { join } from 'node:path';

export const SCENARIOS = ['happy', 'downgrade-signed-version', 'downgrade-legacy-signature', 'honest-older', 'tampered', 'wrong-key'];

export function generate(scenario, artifacts) {
  const { target } = artifacts;
  let version;
  let pick;
  switch (scenario) {
    case 'happy':
      version = '0.0.2';
      pick = artifacts.v2;
      break;
    case 'downgrade-signed-version':
      // The CVE scenario: announce a huge version, serve the validly signed OLD artifact.
      version = '9.9.9';
      pick = artifacts.v1;
      break;
    case 'downgrade-legacy-signature':
      // Attacker serves an old release signed WITHOUT a signed version (legacy signature) under an inflated version.
      // Only requireSignedVersion=true stops this (MissingSignedVersion); this is what the inversion check flips.
      version = '9.9.9';
      pick = artifacts.legacy;
      break;
    case 'honest-older':
      version = '0.0.1';
      pick = artifacts.v1;
      break;
    case 'tampered':
      version = '0.0.2';
      pick = { url: artifacts.tampered.url, signature: artifacts.v2.signature };
      break;
    case 'wrong-key':
      version = '0.0.2';
      pick = artifacts.wrong;
      break;
    default:
      throw new Error(`unknown scenario: ${scenario}`);
  }
  return {
    version,
    notes: `e2e scenario ${scenario}`,
    pub_date: '2026-01-01T00:00:00Z',
    platforms: { [target]: { url: pick.url, signature: pick.signature } },
  };
}

if (import.meta.url === `file://${process.argv[1]}`) {
  const [scenario, outdir] = process.argv.slice(2);
  if (!scenario || !outdir) {
    console.error('usage: make-manifest.mjs <scenario> <outdir> (reads <outdir>/index.json)');
    process.exit(2);
  }
  const artifacts = JSON.parse(readFileSync(join(outdir, 'index.json'), 'utf8'));
  mkdirSync(outdir, { recursive: true });
  writeFileSync(join(outdir, 'latest.json'), JSON.stringify(generate(scenario, artifacts), null, 2));
}
