// Composition root. Built-in commands are NOT registered here: each feature plan exposes a
// register<Feature>Commands(services) function and plan 01-21 aggregates them.
import { createIpcBackend, createIpcIndexBackend } from "../model/ipc-backend";
import { MetadataCache, type IndexBackend } from "../model/MetadataCache";
import type { VaultBackend } from "../model/backend";
import { Vault } from "../model/Vault";
import { Bookmarks, type BookmarkStore } from "../model/Bookmarks";
import { loadBookmarks, saveBookmarks } from "../ipc/bookmarks";
import type { LinkActions } from "../editor/links/follow";
import { defaultSourcePath } from "../editor/links/autocomplete";
import { buildExtensions } from "../editor/extensions";
import { BufferStore, saveNotifier, type ExtensionsFactory } from "./BufferStore";
import { CommandRegistry } from "./CommandRegistry";
import { createLinkActions } from "./link-commands";
import { Workspace } from "./Workspace";

export interface Services {
  vault: Vault;
  bufferStore: BufferStore;
  metadataCache: MetadataCache;
  workspace: Workspace;
  commands: CommandRegistry;
  bookmarks: Bookmarks;
}

export function createServices(
  backend: VaultBackend = createIpcBackend(),
  extensionsFactory?: ExtensionsFactory,
  indexBackend: IndexBackend = createIpcIndexBackend(),
  bookmarkStore: BookmarkStore = { load: loadBookmarks, save: saveBookmarks },
): Services {
  const vault = new Vault(backend);
  // eslint-disable-next-line prefer-const -- referenced lazily by the factory below
  let bufferStore: BufferStore;
  const factory: ExtensionsFactory =
    extensionsFactory ??
    ((note) =>
      buildExtensions("live", note, {
        extra: [saveNotifier(note.path, (p) => bufferStore.peek(p))],
        // Lazy: metadataCache/workspace are defined below, before any buffer is ever built.
        links: {
          resolver: (linktext, source) => ({ path: metadataCache.getFirstLinkpathDest(linktext, source)?.path ?? null }),
          actions: linkActions,
          autocomplete: { vault, metadataCache, getSourcePath: defaultSourcePath },
        },
      }));
  bufferStore = new BufferStore(vault, factory);
  const metadataCache = new MetadataCache(vault, indexBackend);
  const workspace = new Workspace(vault, bufferStore);
  // Obsidian-style resolution (closest match, aliases of path/extension) replaces the basename default.
  workspace.linkResolver = (linktext, source) => metadataCache.getFirstLinkpathDest(linktext, source);
  const commands = new CommandRegistry();
  const linkActions: LinkActions = createLinkActions({ vault, bufferStore, metadataCache, workspace });
  const bookmarks = new Bookmarks(bookmarkStore);
  bookmarks.attach(vault);
  return { vault, bufferStore, metadataCache, workspace, commands, bookmarks };
}

let instance: Services | null = null;

/** Lazily created app-wide singleton over the real ipc backend. */
export function services(): Services {
  instance ??= createServices();
  return instance;
}
