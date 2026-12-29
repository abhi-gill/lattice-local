// Obsidian `FileManager` facade (PLGN-05). The surface the four curated plugins touch:
//   - processFrontMatter(file, fn) — the BYTE-STABLE per-key range splice (frontmatter.ts). The
//     single most data-dangerous member in the shim: it NEVER re-serialises the YAML block; it
//     diffs the mutated object and applies one CST range edit per changed key (05-RESEARCH Pitfall;
//     threat T-05-15-1; CLAUDE.md "never silently rewrite files, preserve YAML key order+comments").
//   - trashFile / renameFile — thin delegations to the vault facade, so they inherit its sha/WriteLog
//     conflict model and watcher-echo suppression (never bypassing WriteLog — T-05-11-2).
//
// processFrontMatter writes through `vault.process(file, …)`: the transform runs against the bytes
// read AT write time (not a stale snapshot), so the splice and the sha-guarded write are one atomic
// read→modify — exactly Obsidian's contract.
import type { TFile } from "../../model/TFile";
import type { TFolder } from "../../model/TFolder";
import { editFrontMatter, type FrontMatter } from "./frontmatter";
import type { VaultFacade } from "./vault-facade";

/** Obsidian passes a 3rd `options` arg (e.g. `{ atomic }`); Lattice's write path is always atomic. */
export interface ProcessFrontMatterOptions {
  atomic?: boolean;
}

export class FileManager {
  constructor(private readonly vault: VaultFacade) {}

  /** Move a file/folder to the OS trash (reuses the model vault's trash — never a hard delete). */
  trashFile(file: TFile | TFolder, system?: boolean): Promise<void> {
    return this.vault.trash(file, system);
  }

  /** Rename/move a file, inheriting the vault facade's sha/WriteLog model + link updates. */
  renameFile(file: TFile | TFolder, newPath: string): Promise<void> {
    return this.vault.rename(file, newPath);
  }

  /**
   * Read the file, hand its frontmatter to `fn` as a plain object, and write back a BYTE-STABLE
   * splice of only the keys `fn` changed. Resolves once the write settles. The whole read→splice→
   * write is a single `vault.process`, so a concurrent edit is caught by the model's sha check
   * rather than silently clobbered.
   */
  async processFrontMatter(
    file: TFile,
    fn: (frontmatter: FrontMatter) => void,
    options?: ProcessFrontMatterOptions,
  ): Promise<void> {
    void options; // always atomic via the vault facade's read→modify
    await this.vault.process(file, (data) => editFrontMatter(data, fn));
  }
}
