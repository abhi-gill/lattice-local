import type { TFile } from "./TFile";

export type TAbstractFile = TFile | TFolder;

function nameOf(path: string): string {
  const i = path.lastIndexOf("/");
  return i < 0 ? path : path.slice(i + 1);
}

export class TFolder {
  path: string;
  name: string;
  parent: TFolder | null = null;
  children: TAbstractFile[] = [];

  constructor(path: string) {
    this.path = path;
    this.name = path === "/" ? "" : nameOf(path);
  }

  isRoot(): boolean {
    return this.parent === null && this.path === "/";
  }

  /** Internal: re-path after rename. */
  setPath(path: string): void {
    this.path = path;
    this.name = nameOf(path);
  }
}
