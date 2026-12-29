import type { TFolder } from "./TFolder";

export interface FileStats {
  ctime: number;
  mtime: number;
  size: number;
}

export function splitName(name: string): { basename: string; extension: string } {
  const i = name.lastIndexOf(".");
  // Dotfiles (".hidden") and trailing dots have no extension.
  if (i <= 0 || i === name.length - 1) return { basename: name, extension: "" };
  return { basename: name.slice(0, i), extension: name.slice(i + 1) };
}

export class TFile {
  path: string;
  name: string;
  basename: string;
  extension: string;
  stat: FileStats;
  parent: TFolder | null = null;

  constructor(path: string, stat: FileStats) {
    this.path = path;
    this.stat = stat;
    this.name = "";
    this.basename = "";
    this.extension = "";
    this.setPath(path);
  }

  /** Internal: re-path after rename (the same object keeps its identity). */
  setPath(path: string): void {
    this.path = path;
    this.name = path.slice(path.lastIndexOf("/") + 1);
    const { basename, extension } = splitName(this.name);
    this.basename = basename;
    this.extension = extension;
  }
}
