// Pure, read-only PM board model derived from obsidian-pm style frontmatter. No IO, never writes.
import { parseFrontmatter } from "../frontmatter";

export interface Ticket {
  id: string;
  title: string;
  status: string;
  priority: string;
  type: string;
  deps: string[];
  unknownDeps: string[];
  blocked: boolean;
  gated: boolean;
  gate: string;
  delegated: boolean;
  delegatedSession: string;
  overdue: boolean;
  due: string;
  logTail: string;
  path: string;
  duplicate: boolean;
}

export interface BoardColumn {
  status: string;
  label: string;
  tickets: Ticket[];
}

export interface BoardProject {
  id: string;
  title: string;
  path: string;
  tickets: Ticket[];
  columns: BoardColumn[];
  progress: { done: number; total: number };
}

export interface BoardModel {
  projects: BoardProject[];
  warnings: string[];
  errorRows: { path: string; message: string }[];
}

export const MAX_BYTES = 2 * 1024 * 1024;
const CLAMP = 500;
const KNOWN = ["todo", "in-progress", "blocked", "review", "done", "cancelled"];
const LABELS: Record<string, string> = {
  todo: "To do",
  "in-progress": "In progress",
  blocked: "Blocked",
  review: "Review",
  done: "Done",
  cancelled: "Cancelled",
};

const clamp = (s: string): string => (s.length > CLAMP ? s.slice(0, CLAMP) : s);

function str(v: unknown): string {
  if (v === null || v === undefined) return "";
  if (v instanceof Date) return Number.isNaN(v.getTime()) ? "" : v.toISOString().slice(0, 10);
  if (typeof v === "string") return v.trim();
  if (typeof v === "number" || typeof v === "boolean") return String(v);
  return "";
}

function dirOf(path: string): string {
  const i = path.lastIndexOf("/");
  return i < 0 ? "" : path.slice(0, i);
}
function baseOf(path: string): string {
  return path.slice(path.lastIndexOf("/") + 1);
}

function logTailOf(text: string): string {
  const lines = text.split(/\r?\n/);
  const start = lines.findIndex((l) => /^## Log[ \t]*$/.test(l));
  if (start < 0) return "";
  let last = "";
  for (let i = start + 1; i < lines.length; i++) {
    if (/^#{1,6}\s/.test(lines[i])) break;
    if (lines[i].trim() !== "") last = lines[i].trim();
  }
  return clamp(last);
}

function isDone(s: string): boolean {
  return s === "done" || s === "cancelled";
}

export function buildBoardModel(
  files: { path: string; text: string }[],
  opts: { today: Date; maxBytes?: number },
): BoardModel {
  const maxBytes = opts.maxBytes ?? MAX_BYTES;
  const warnings: string[] = [];
  const errorRows: { path: string; message: string }[] = [];
  const todayKey = `${opts.today.getFullYear()}-${String(opts.today.getMonth() + 1).padStart(2, "0")}-${String(opts.today.getDate()).padStart(2, "0")}`;

  const parsedCache = new Map<string, ReturnType<typeof parseFrontmatter> | null>();
  const parse = (f: { path: string; text: string }) => {
    if (parsedCache.has(f.path)) return parsedCache.get(f.path) ?? null;
    let fm: ReturnType<typeof parseFrontmatter> | null = null;
    if (f.text.length > maxBytes) {
      errorRows.push({ path: f.path, message: "too large" });
    } else {
      try {
        fm = parseFrontmatter(f.text);
      } catch {
        errorRows.push({ path: f.path, message: "could not parse file" });
      }
    }
    parsedCache.set(f.path, fm);
    return fm;
  };

  const projects: BoardProject[] = [];
  const projectFiles = files.filter((f) => baseOf(f.path) === "_project.md").sort((a, b) => a.path.localeCompare(b.path));
  for (const pf of projectFiles) {
    if (pf.text.length > maxBytes) {
      // Cheap sniff avoids parsing huge files; only report if it looks like a board.
      if (/pm-project:\s*true/.test(pf.text.slice(0, 4096))) errorRows.push({ path: pf.path, message: "too large" });
      continue;
    }
    const pfm = parse(pf);
    if (!pfm || !pfm.data || pfm.data["pm-project"] !== true) continue;
    const dir = dirOf(pf.path);
    const prefix = dir ? `${dir}/_tasks/` : "_tasks/";
    const taskFiles = files
      .filter((f) => f.path.startsWith(prefix) && !f.path.slice(prefix.length).includes("/") && f.path.endsWith(".md"))
      .sort((a, b) => a.path.localeCompare(b.path));

    const raw: { path: string; data: Record<string, unknown>; text: string }[] = [];
    for (const tf of taskFiles) {
      const fm = parse(tf);
      if (!fm) continue;
      if (fm.parseError) {
        errorRows.push({ path: tf.path, message: fm.parseError });
        continue;
      }
      if (!fm.data || fm.data["pm-task"] !== true) continue;
      if (str(fm.data.id) === "") {
        errorRows.push({ path: tf.path, message: "ticket has no id" });
        continue;
      }
      raw.push({ path: tf.path, data: fm.data, text: tf.text });
    }

    const counts = new Map<string, number>();
    for (const r of raw) counts.set(str(r.data.id), (counts.get(str(r.data.id)) ?? 0) + 1);
    const projectTitle = clamp(str(pfm.data.title) || str(pfm.data.id) || baseOf(dir) || pf.path);
    for (const [id, n] of counts) if (n > 1) warnings.push(`duplicate id ${id} in ${projectTitle} (${n} tickets)`);

    const statusById = new Map<string, string>();
    for (const r of raw) {
      const id = str(r.data.id);
      if (!statusById.has(id)) statusById.set(id, str(r.data.status).toLowerCase());
    }

    const tickets: Ticket[] = raw.map((r) => {
      const id = str(r.data.id);
      const status = str(r.data.status).toLowerCase() || "todo";
      const depsRaw = Array.isArray(r.data.dependencies) ? r.data.dependencies : [];
      const deps = depsRaw.map(str).filter((d) => d !== "");
      const unknownDeps = deps.filter((d) => !statusById.has(d));
      const blocked =
        !isDone(status) && deps.some((d) => statusById.has(d) && !isDone(statusById.get(d) ?? ""));
      const cf =
        r.data.customFields && typeof r.data.customFields === "object" && !Array.isArray(r.data.customFields)
          ? (r.data.customFields as Record<string, unknown>)
          : {};
      const gate = clamp(str(cf.gate));
      const delegatedSession = clamp(str(cf["delegated-session"]));
      const due = str(r.data.due);
      return {
        id,
        title: clamp(str(r.data.title) || id),
        status,
        priority: str(r.data.priority),
        type: str(r.data.type),
        deps,
        unknownDeps,
        blocked,
        gated: gate !== "",
        gate,
        delegated: delegatedSession !== "",
        delegatedSession,
        overdue: due !== "" && due.slice(0, 10) < todayKey && !isDone(status),
        due,
        logTail: delegatedSession !== "" ? logTailOf(r.text) : "",
        path: r.path,
        duplicate: (counts.get(id) ?? 0) > 1,
      };
    });

    const byStatus = new Map<string, Ticket[]>();
    for (const t of tickets) {
      const key = KNOWN.includes(t.status) ? t.status : "other";
      byStatus.set(key, [...(byStatus.get(key) ?? []), t]);
    }
    const columns: BoardColumn[] = [...KNOWN, "other"]
      .filter((s) => byStatus.has(s))
      .map((s) => ({ status: s, label: s === "other" ? "Other" : LABELS[s], tickets: byStatus.get(s) ?? [] }));

    projects.push({
      id: str(pfm.data.id) || dir,
      title: projectTitle,
      path: pf.path,
      tickets,
      columns,
      progress: { done: tickets.filter((t) => t.status === "done").length, total: tickets.length },
    });
  }
  return { projects, warnings, errorRows };
}
