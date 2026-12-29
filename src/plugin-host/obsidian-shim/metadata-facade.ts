// Obsidian `MetadataCache` over the Phase 1 `src/model/MetadataCache` (PLGN-05).
//
// A thin adapter: the model already mirrors the Rust vault index in Obsidian's vocabulary
// (CachedMetadata with links/embeds/tags/headings/blocks/frontmatter/frontmatterPosition,
// getFirstLinkpathDest, fileToLinktext, resolvedLinks/unresolvedLinks, and the
// changed/deleted/resolve/resolved events). The facade re-exposes exactly the members the four
// curated plugins touch (05-RESEARCH), returning detachable EventRefs so `Component.registerEvent`
// reverses subscriptions on unload. `sections`/`listItems` are intentionally absent (unused by the
// four; would be a silent-wrong shape, so NOT faked — D-01).
import type { CachedMetadata } from "../../editor/grammar/extract";
import type { EventRef as ModelEventRefT } from "../../model/events";
import type { MetadataCache } from "../../model/MetadataCache";
import type { TFile } from "../../model/TFile";
import { detachable, type EventRef } from "./events";

type MetadataEvent = "changed" | "deleted" | "resolve" | "resolved";

export class MetadataCacheFacade {
  private readonly mc: MetadataCache;

  constructor(mc: MetadataCache) {
    this.mc = mc;
  }

  getFileCache(file: { path: string }): CachedMetadata | null {
    return this.mc.getFileCache(file);
  }

  /** Obsidian `getCache(path)`: same CachedMetadata keyed by path. */
  getCache(path: string): CachedMetadata | null {
    return this.mc.getCache(path);
  }

  getFirstLinkpathDest(linkpath: string, sourcePath: string): TFile | null {
    return this.mc.getFirstLinkpathDest(linkpath, sourcePath);
  }

  fileToLinktext(file: TFile, sourcePath: string, omitMdExtension = true): string {
    return this.mc.fileToLinktext(file, sourcePath, omitMdExtension);
  }

  get resolvedLinks(): Record<string, Record<string, number>> {
    return this.mc.resolvedLinks;
  }

  get unresolvedLinks(): Record<string, Record<string, number>> {
    return this.mc.unresolvedLinks;
  }

  on(name: MetadataEvent, callback: (...args: unknown[]) => unknown, ctx?: unknown): EventRef {
    return detachable(this.mc, this.mc.on(name, callback, ctx));
  }

  offref(ref: EventRef): void {
    this.mc.offref(ref as unknown as ModelEventRefT);
  }
}
