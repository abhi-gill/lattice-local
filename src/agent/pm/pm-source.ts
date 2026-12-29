// AgentSource for the PM board: reads candidate _project.md / _tasks/*.md via the read-only IO seam.
import type { AgentIO } from "../io";
import type { AgentSource } from "../store.svelte";
import { buildBoardModel, type BoardModel } from "./pm-model";

function isCandidate(path: string): boolean {
  if (!path.endsWith(".md")) return false;
  return path === "_project.md" || path.endsWith("/_project.md") || path.startsWith("_tasks/") || path.includes("/_tasks/");
}

export const boardSource: AgentSource<BoardModel> = {
  id: "board",
  interested: isCandidate,
  async load(io: AgentIO): Promise<BoardModel> {
    const files: { path: string; text: string }[] = [];
    for (const path of io.list().filter(isCandidate)) {
      const text = await io.read(path);
      if (text !== null) files.push({ path, text });
    }
    return buildBoardModel(files, { today: new Date() });
  },
};
