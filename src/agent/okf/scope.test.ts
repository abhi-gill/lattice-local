import { existsSync, readdirSync, readFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { compileExclusion, LintConfigError, parseLintConfig, selectBundle } from "./scope";

const GOLDEN = "fixtures/okf-golden";
const expected = JSON.parse(readFileSync(`${GOLDEN}/expected.json`, "utf8")) as {
  vaults: Record<string, { files: number; excluded: number }>;
};

/** Node-fs golden loader: every file under a vault dir as POSIX relative paths (including dot dirs). */
function walkAll(root: string, dir = ""): string[] {
  const out: string[] = [];
  for (const e of readdirSync(join(root, dir), { withFileTypes: true })) {
    const rel = dir ? `${dir}/${e.name}` : e.name;
    if (e.isDirectory()) out.push(...walkAll(root, rel));
    else if (e.isFile()) out.push(rel);
  }
  return out;
}
const readOrNull = (p: string): string | null => (existsSync(p) ? readFileSync(p, "utf8") : null);

describe("compileExclusion", () => {
  it("handles trim, ./, trailing slash, empty, prefix, exact, basename glob and metachars", () => {
    expect(compileExclusion("  People/  ")("People/a.md")).toBe(true);
    expect(compileExclusion("./People")("People/deep/a.md")).toBe(true);
    expect(compileExclusion("People")("People")).toBe(true);
    expect(compileExclusion("People")("PeopleX/a.md")).toBe(false); // prefix needs the slash
    expect(compileExclusion("People")("x/People/a.md")).toBe(false); // anchored at the root
    expect(compileExclusion("AGENTS.md")("AGENTS.md")).toBe(true);
    expect(compileExclusion("AGENTS.md")("sub/AGENTS.md")).toBe(false);
    for (const empty of ["", "   ", "./"]) expect(compileExclusion(empty)("anything.md")).toBe(false);
    const glob = compileExclusion("draft-*.md");
    expect(glob("draft-1.md")).toBe(true);
    expect(glob("sub/draft-2.md")).toBe(true); // basename only
    expect(glob("draft-x/readme.md")).toBe(false); // directory names are not matched
    expect(glob("draftx1.md")).toBe(false);
    expect(compileExclusion("*.base~")("a/b.base~")).toBe(true);
    // metacharacters escaped and anchored: "." and "+" are literal, no ReDoS-style constructs
    const meta = compileExclusion("a.b+(c)*.md");
    expect(meta("a.b+(c)zz.md")).toBe(true);
    expect(meta("aXb+(c)zz.md")).toBe(false);
    expect(meta("pre-a.b+(c)zz.md")).toBe(false);
  });
});

describe("parseLintConfig", () => {
  it("unions never_read.paths and exclude, in that order", () => {
    const s = parseLintConfig(
      JSON.stringify({ never_read: { paths: ["secret/", "never.md"] } }),
      JSON.stringify({ exclude: ["scratch/", "draft-*.md"], rules: { "tags-type": "error", "x-rule": "off" } }),
    );
    expect(s.entries).toEqual(["secret/", "never.md", "scratch/", "draft-*.md"]);
    expect(s.excluded("secret/a.md")).toBe(true);
    expect(s.excluded("sub/draft-1.md")).toBe(true);
    expect(s.excluded("keep.md")).toBe(false);
    expect(s.config.rules).toEqual({ "tags-type": "error", "x-rule": "off" });
  });

  it("treats missing files as empty and ignores absent keys", () => {
    const s = parseLintConfig(null, null);
    expect(s.entries).toEqual([]);
    expect(s.config).toEqual({});
    expect(s.excluded("a.md")).toBe(false);
    expect(parseLintConfig("{}", "{}").entries).toEqual([]);
  });

  it("throws the oracle's messages", () => {
    expect(() => parseLintConfig("{nope", null)).toThrow(LintConfigError);
    expect(() => parseLintConfig("{nope", null)).toThrow(/^could not read _System\/jobs\.json: /);
    expect(() => parseLintConfig(JSON.stringify({ never_read: { paths: 5 } }), null)).toThrow(
      /^could not read _System\/jobs\.json: /,
    );
    expect(() => parseLintConfig(null, JSON.stringify({ exclude: "x" }))).toThrow(
      '.okflintrc.json: "exclude" must be an array',
    );
    expect(() => parseLintConfig(null, "{x")).toThrow(/^Could not parse \.okflintrc\.json: /);
    expect(() => parseLintConfig(null, "[1]")).not.toThrow(); // arrays are objects in the oracle too
    expect(() => parseLintConfig(null, "3")).toThrow("Invalid config in .okflintrc.json: expected an object.");
    expect(() => parseLintConfig(null, "null")).toThrow("Invalid config in .okflintrc.json: expected an object.");
    expect(() => parseLintConfig(null, JSON.stringify({ rules: 1 }))).toThrow(
      'Invalid config in .okflintrc.json: "rules" must be an object.',
    );
    expect(() => parseLintConfig(null, JSON.stringify({ rules: { a: "fatal" } }), "/abs/.okflintrc.json")).toThrow(
      'Invalid config in /abs/.okflintrc.json: rule "a" must be one of "off", "warning", "error".',
    );
    for (const sev of ["off", "warning", "error"]) {
      expect(parseLintConfig(null, JSON.stringify({ rules: { a: sev } })).config.rules).toEqual({ a: sev });
    }
  });

  const oracle = `${homedir()}/Github/okf-vault-fixture/scripts`;
  it.runIf(existsSync(`${oracle}/okf-lint.mjs`))("error strings exist verbatim in the oracle sources", () => {
    const wrapper = readFileSync(`${oracle}/okf-lint.mjs`, "utf8");
    const vendor = readFileSync(`${oracle}/vendor/okf-lint.mjs`, "utf8");
    expect(wrapper).toContain("could not read ${JOBS_FILE}: ${err.message}");
    expect(wrapper).toContain('${RC_FILE}: "exclude" must be an array');
    expect(vendor).toContain("Could not parse ${source}: ${error.message}");
    expect(vendor).toContain("Invalid config in ${source}: expected an object.");
    expect(vendor).toContain('Invalid config in ${source}: "rules" must be an object.');
    expect(vendor).toContain("Invalid config in ${source}: rule \"${id}\" must be one of");
  });
});

describe("selectBundle", () => {
  it("keeps .md case-insensitively and skips dotted/ignored directories at any depth", () => {
    const { files } = selectBundle([
      "a.md", "X.MD", "readme.txt", ".hidden/a.md", "deep/.git/a.md", "node_modules/a.md", "a/node_modules/b.md",
      "dist/a.md", "x/coverage/a.md", ".x.md", "deep/.y.md", "ünï/a.md", "notdist/a.md",
    ]);
    expect(files.map((f) => f.relPath).sort()).toEqual(
      [".x.md", "X.MD", "a.md", "deep/.y.md", "notdist/a.md", "ünï/a.md"].sort(),
    ); // dotted FILES kept (documented divergence), dotted/ignored DIRS dropped
  });

  it("sorts with localeCompare and flags reserved kinds by lowercased basename", () => {
    const paths = ["b.md", "Zeta.md", "alpha.md", "X.MD", "ünï/a.md", "index.md", "nested/INDEX.md", "a/Log.md"];
    const { files } = selectBundle(paths);
    expect(files.map((f) => f.relPath)).toEqual([...paths].sort((a, b) => a.localeCompare(b)));
    const by = Object.fromEntries(files.map((f) => [f.relPath, f]));
    expect(by["index.md"]).toMatchObject({ reserved: true, reservedKind: "index", isBundleRootIndex: true });
    expect(by["nested/INDEX.md"]).toMatchObject({ reserved: true, reservedKind: "index", isBundleRootIndex: false });
    expect(by["a/Log.md"]).toMatchObject({ reserved: true, reservedKind: "log", isBundleRootIndex: false });
    expect(by["b.md"]).toMatchObject({ reserved: false, reservedKind: null });
  });

  it("applies exclusions before the set is built and counts them", () => {
    const { files, excludedCount } = selectBundle(["a.md", "s/b.md", "c.md"], compileExclusion("s/"));
    expect(files.map((f) => f.relPath)).toEqual(["a.md", "c.md"]);
    expect(excludedCount).toBe(1);
  });

  it("reproduces the golden in-scope and excluded counts for every vault", () => {
    for (const [name, want] of Object.entries(expected.vaults)) {
      const root = `${GOLDEN}/${name}`;
      const scope = parseLintConfig(readOrNull(`${root}/_System/jobs.json`), readOrNull(`${root}/.okflintrc.json`));
      const sel = selectBundle(walkAll(root), scope.excluded);
      expect({ name, files: sel.files.length, excluded: sel.excludedCount }).toEqual({
        name,
        files: want.files,
        excluded: want.excluded,
      });
    }
  });
});
