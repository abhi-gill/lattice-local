// The version lives in four places: package.json, src-tauri/tauri.conf.json, src-tauri/Cargo.toml ([package]) and the
// `lattice` entry of src-tauri/Cargo.lock. They must agree, or the updater, the bundle and the tag drift apart.
// `node scripts/check-versions.mjs` (ci) checks that they agree; `--tag vX.Y.Z` also checks they match a release tag
// (the release-please workflow runs it on the tag before it starts the build). Exit 0 = ok, 1 = a mismatch or an
// unreadable file, 2 = bad usage. Pure: it reads four files and prints, it writes nothing.
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const REPO = path.resolve(here, "..");
const SEMVER = /^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?$/;

function read(root, rel) {
  return fs.readFileSync(path.join(root, rel), "utf8");
}

function jsonVersion(root, rel) {
  const v = JSON.parse(read(root, rel)).version;
  if (typeof v !== "string") throw new Error(`${rel} has no "version" string`);
  return v;
}

/** `version = "x"` inside the [package] table of a Cargo.toml (the first table; stops at the next [header]). */
export function cargoTomlVersion(text) {
  let inPackage = false;
  for (const raw of text.split("\n")) {
    const line = raw.trim();
    if (line.startsWith("[")) inPackage = line === "[package]";
    else if (inPackage) {
      const m = /^version\s*=\s*"([^"]+)"\s*(?:#.*)?$/.exec(line);
      if (m) return m[1];
    }
  }
  throw new Error('src-tauri/Cargo.toml has no [package] version = "..."');
}

/** The version of one package in a Cargo.lock: the `version` line right after `name = "<name>"` in a [[package]] entry. */
export function cargoLockVersion(text, name) {
  const re = new RegExp(`^\\[\\[package\\]\\]\\nname = "${name.replace(/[^A-Za-z0-9_-]/g, "")}"\\nversion = "([^"]+)"`, "m");
  const m = re.exec(text);
  if (!m) throw new Error(`src-tauri/Cargo.lock has no package "${name}"`);
  return m[1];
}

/** All four versions, or throws when a file cannot be read. */
export function versions(root = REPO) {
  return {
    "package.json": jsonVersion(root, "package.json"),
    "src-tauri/tauri.conf.json": jsonVersion(root, "src-tauri/tauri.conf.json"),
    "src-tauri/Cargo.toml": cargoTomlVersion(read(root, "src-tauri/Cargo.toml")),
    "src-tauri/Cargo.lock (lattice)": cargoLockVersion(read(root, "src-tauri/Cargo.lock"), "lattice"),
  };
}

/** The problems, as sentences; [] when every file agrees (and equals the tag's version, when a tag is given). */
export function check(root = REPO, { tag } = {}) {
  let found;
  try {
    found = versions(root);
  } catch (e) {
    return [`cannot read the versions: ${e.message}`];
  }
  const problems = [];
  const entries = Object.entries(found);
  for (const [file, v] of entries) if (!SEMVER.test(v)) problems.push(`${file}: "${v}" is not a semantic version`);
  const [firstFile, first] = entries[0];
  for (const [file, v] of entries.slice(1)) {
    if (v !== first) problems.push(`${file} is ${v} but ${firstFile} is ${first}`);
  }
  if (tag !== undefined) {
    const m = /^v(\d+\.\d+\.\d+.*)$/.exec(tag);
    if (!m) problems.push(`the tag "${tag}" is not vX.Y.Z`);
    else for (const [file, v] of entries) if (v !== m[1]) problems.push(`${file} is ${v} but the tag is ${tag}`);
  }
  return problems;
}

function main(argv) {
  let tag;
  let root = REPO;
  for (let i = 0; i < argv.length; i++) {
    if (argv[i] === "--tag" && argv[i + 1]) tag = argv[++i];
    else if (argv[i] === "--root" && argv[i + 1]) root = path.resolve(argv[++i]);
    else {
      console.error("usage: node scripts/check-versions.mjs [--tag vX.Y.Z] [--root DIR]");
      return 2;
    }
  }
  const problems = check(root, { tag });
  if (problems.length) {
    for (const p of problems) console.error(`version check: ${p}`);
    return 1;
  }
  const v = Object.values(versions(root))[0];
  console.log(`version check: all four files say ${v}${tag ? ` and match ${tag}` : ""}`);
  return 0;
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) process.exit(main(process.argv.slice(2)));
