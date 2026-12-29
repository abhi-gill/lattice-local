#!/usr/bin/env node
'use strict';
// Static API-surface scanner for Obsidian plugin main.js files, using the
// TypeScript COMPILER API (symbol resolution) — NOT regex over minified code.
// Real plugin bundles rename `require("obsidian")` to one-letter aliases (`e`,
// `t`), so a naive grep over-counts; resolving identifiers through the symbol
// table is the whole point (05-RESEARCH "Static scan"; Pitfall 3 / Don't
// Hand-Roll: "Regex over minified code" -> "TypeScript compiler API symbol
// resolution").
//
// For each input main.js it writes a sibling plugin-api-surface.json:
//   { exports: [...],          // obsidian named exports actually used
//     instanceMembers: [...],  // app.<a>.<b> instance-member accesses
//     requireTargets: [...] }  // every module the plugin require()s
// i.e. fixtures/plugins/<set>/<id>/plugin-api-surface.json.
//
// Usage:
//   node scripts/scan-plugin-api.mjs <main.js> [<main.js> ...]
//       scan the given plugin file(s); defaults to the committed synthetic
//       corpus when no path is given (the CI smoke input; real plugins are
//       fetched separately and gitignored).
//   node scripts/scan-plugin-api.mjs --check [<root>]
//       assert every obsidian export used by a scanned plugin is implemented OR
//       explicitly declared unsupported, by diffing against the shim baseline
//       lists src/plugin-host/manifest/{implemented,unsupported}.json (05-20).
//       Scans every plugin-api-surface.json under <root> (default
//       fixtures/plugins). Exits non-zero and prints the offending member(s) if
//       any used export is in NEITHER list — the mechanical guard that a future
//       shim change or plugin re-pin can't silently drop support (Pitfall 3,
//       PLGN-05 success criterion 1 & 4). "Run any plugin" is never the gate.

import ts from 'typescript';
import { fileURLToPath } from 'node:url';
import { dirname, join, resolve } from 'node:path';
import {
  readFileSync,
  writeFileSync,
  existsSync,
  readdirSync,
  statSync,
} from 'node:fs';

const HERE = dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = resolve(HERE, '..');
const SYNTHETIC_DIR = join(REPO_ROOT, 'fixtures', 'plugins', 'synthetic');
const PLUGINS_DIR = join(REPO_ROOT, 'fixtures', 'plugins');
// The shim compat baselines (05-20): implemented is DERIVED from the obsidian-module registry and
// unsupported is the explicit loud-fail list; report.test.ts asserts they partition the live
// registry so they cannot silently drift.
const MANIFEST_DIR = join(REPO_ROOT, 'src', 'plugin-host', 'manifest');
const IMPLEMENTED = join(MANIFEST_DIR, 'implemented.json');
const UNSUPPORTED = join(MANIFEST_DIR, 'unsupported.json');

// Baselines are `{ "members": [...] }` objects (05-20); tolerate a bare array for forward/back compat.
function readMembers(file) {
  const parsed = JSON.parse(readFileSync(file, 'utf8'));
  const members = Array.isArray(parsed) ? parsed : parsed.members;
  if (!Array.isArray(members)) {
    throw new Error(`baseline ${file} has no "members" array`);
  }
  return members;
}

const OBSIDIAN = 'obsidian';

function uniqSort(set) {
  return [...set].sort((a, b) => a.localeCompare(b));
}

// Is this CallExpression a `require("<module>")` call? Returns the module
// string, or null.
function requireArg(node) {
  if (
    ts.isCallExpression(node) &&
    ts.isIdentifier(node.expression) &&
    node.expression.text === 'require' &&
    node.arguments.length === 1 &&
    ts.isStringLiteralLike(node.arguments[0])
  ) {
    return node.arguments[0].text;
  }
  return null;
}

// Walk `app.<a>.<b>` / `this.app.<a>.<b>` chains and return the "<a>.<b>" pair.
// Returns null if the access is not rooted at an `app` object.
function appMemberPair(node) {
  // node is the outer PropertyAccessExpression: <inner>.<b>
  if (!ts.isPropertyAccessExpression(node)) return null;
  const inner = node.expression;
  if (!ts.isPropertyAccessExpression(inner)) return null;
  const root = inner.expression;
  const rootIsApp =
    (ts.isIdentifier(root) && root.text === 'app') ||
    (ts.isPropertyAccessExpression(root) && root.name.text === 'app' &&
      root.expression.kind === ts.SyntaxKind.ThisKeyword);
  if (!rootIsApp) return null;
  return `${inner.name.text}.${node.name.text}`;
}

function scanFile(filePath) {
  const abs = resolve(filePath);
  if (!existsSync(abs)) throw new Error(`no such file: ${filePath}`);

  const program = ts.createProgram([abs], {
    allowJs: true,
    checkJs: false,
    noResolve: true, // we never need to resolve "obsidian" itself
    noLib: true,
    module: ts.ModuleKind.CommonJS,
    target: ts.ScriptTarget.ESNext,
    types: [],
  });
  const checker = program.getTypeChecker();
  const sf = program.getSourceFile(abs);
  if (!sf) throw new Error(`TypeScript could not load ${filePath}`);

  const exportsUsed = new Set();
  const requireTargets = new Set();
  const instanceMembers = new Set();
  // Symbols bound to the whole `obsidian` module (namespace form).
  const nsSymbols = new Set();
  // Pending namespace identifier declarations to resolve after the walk.
  const nsDeclIdents = [];

  // Pass 1: find require() calls, their module targets, and how `obsidian`
  // is bound (destructuring vs namespace vs inline member access).
  const visit1 = (node) => {
    const mod = requireArg(node);
    if (mod !== null) {
      requireTargets.add(mod.replace(/^node:/, ''));

      if (mod === OBSIDIAN) {
        const parent = node.parent;
        // Form A: const { Plugin, Notice: n } = require('obsidian')
        if (
          parent &&
          ts.isVariableDeclaration(parent) &&
          parent.name &&
          ts.isObjectBindingPattern(parent.name)
        ) {
          for (const el of parent.name.elements) {
            // propertyName is the original export when renamed; else name.
            const exp = (el.propertyName || el.name);
            if (ts.isIdentifier(exp)) exportsUsed.add(exp.text);
          }
        } else if (
          // Form B: const obs = require('obsidian')  (namespace binding)
          parent &&
          ts.isVariableDeclaration(parent) &&
          parent.name &&
          ts.isIdentifier(parent.name)
        ) {
          nsDeclIdents.push(parent.name);
        }
      }
    }

    // Form C: require('obsidian').Plugin  (inline member access)
    if (ts.isPropertyAccessExpression(node)) {
      const innerMod = requireArg(node.expression);
      if (innerMod === OBSIDIAN) exportsUsed.add(node.name.text);
    }

    ts.forEachChild(node, visit1);
  };
  visit1(sf);

  // Resolve the namespace-binding identifiers to symbols so aliased/minified
  // member accesses can be attributed to the obsidian module.
  for (const ident of nsDeclIdents) {
    const sym = checker.getSymbolAtLocation(ident);
    if (sym) nsSymbols.add(sym);
  }

  // Pass 2: namespace member accesses (`obs.Plugin`) + app.<a>.<b> chains.
  const visit2 = (node) => {
    if (ts.isPropertyAccessExpression(node)) {
      const obj = node.expression;
      if (ts.isIdentifier(obj) && nsSymbols.size > 0) {
        const sym = checker.getSymbolAtLocation(obj);
        if (sym && nsSymbols.has(sym)) exportsUsed.add(node.name.text);
      }
      const pair = appMemberPair(node);
      if (pair) instanceMembers.add(pair);
    }
    ts.forEachChild(node, visit2);
  };
  visit2(sf);

  const surface = {
    exports: uniqSort(exportsUsed),
    instanceMembers: uniqSort(instanceMembers),
    requireTargets: uniqSort(requireTargets),
  };

  const outPath = join(dirname(abs), 'plugin-api-surface.json');
  writeFileSync(outPath, JSON.stringify(surface, null, 2) + '\n');
  return { outPath, surface };
}

function listSyntheticMains() {
  if (!existsSync(SYNTHETIC_DIR)) return [];
  return readdirSync(SYNTHETIC_DIR)
    .map((d) => join(SYNTHETIC_DIR, d, 'main.js'))
    .filter((p) => existsSync(p) && statSync(p).isFile());
}

// Recursively collect existing plugin-api-surface.json files under
// fixtures/plugins/** for the --check gate.
function listSurfaces(root) {
  const out = [];
  if (!existsSync(root)) return out;
  for (const name of readdirSync(root)) {
    const p = join(root, name);
    const st = statSync(p);
    if (st.isDirectory()) out.push(...listSurfaces(p));
    else if (name === 'plugin-api-surface.json') out.push(p);
  }
  return out;
}

function runCheck(root = PLUGINS_DIR) {
  if (!existsSync(IMPLEMENTED) || !existsSync(UNSUPPORTED)) {
    console.error(
      'MISSING baseline: src/plugin-host/manifest/{implemented,unsupported}.json ' +
        'not present — the scanner gate cannot run without the shim baselines (05-20).',
    );
    return 1;
  }
  const implemented = new Set(readMembers(IMPLEMENTED));
  const unsupported = new Set(readMembers(UNSUPPORTED));
  const known = new Set([...implemented, ...unsupported]);

  const surfaces = listSurfaces(root);
  if (surfaces.length === 0) {
    console.error(
      `no plugin-api-surface.json files found under ${root} — run the scanner over the corpus first.`,
    );
    return 1;
  }

  const missing = new Map(); // export -> [plugin paths]
  for (const sp of surfaces) {
    const { exports } = JSON.parse(readFileSync(sp, 'utf8'));
    for (const exp of exports ?? []) {
      if (!known.has(exp)) {
        if (!missing.has(exp)) missing.set(exp, []);
        missing.get(exp).push(sp);
      }
    }
  }

  if (missing.size > 0) {
    console.error(
      'UNCOVERED obsidian exports used by a curated plugin — neither implemented nor explicitly\n' +
        'declared unsupported. Silent partial support is forbidden (Pitfall 3): implement the member\n' +
        'or add it to src/plugin-host/manifest/unsupported.json with an honest reason.',
    );
    for (const [exp, where] of missing) {
      const rels = where.map((w) => (w.startsWith(REPO_ROOT) ? w.slice(REPO_ROOT.length + 1) : w));
      console.error(`  - obsidian.${exp}  (used by: ${rels.join(', ')})`);
    }
    return 1;
  }
  console.log(
    `--check OK: every obsidian export used across ${surfaces.length} scanned plugin(s) is implemented ` +
      `(${implemented.size}) or explicitly declared unsupported (${unsupported.size}). Run-any-plugin is never the gate.`,
  );
  return 0;
}

function main() {
  const args = process.argv.slice(2);
  if (args.includes('--check')) {
    // Optional positional root after --check (used by the scan-gate test with a temp corpus);
    // defaults to fixtures/plugins.
    const root = args.filter((a) => !a.startsWith('--'))[0];
    process.exit(runCheck(root ? resolve(root) : undefined));
  }

  const inputs = args.filter((a) => !a.startsWith('--'));
  const files = inputs.length > 0 ? inputs : listSyntheticMains();
  if (files.length === 0) {
    console.error('no inputs: pass a main.js path, or commit the synthetic corpus first.');
    process.exit(1);
  }

  for (const f of files) {
    const { outPath, surface } = scanFile(f);
    const rel = outPath.startsWith(REPO_ROOT) ? outPath.slice(REPO_ROOT.length + 1) : outPath;
    console.log(
      `scanned ${f}: ${surface.exports.length} export(s), ` +
        `${surface.instanceMembers.length} app member(s), ` +
        `${surface.requireTargets.length} require target(s) -> ${rel}`,
    );
  }
}

main();
