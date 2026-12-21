// How a tool call reads in the chat: its title line and, for edits, its diff.

import type { Json } from "./protocol";
import type { ToolRow } from "./model.svelte";

/** Path shown relative to the session folder when it is inside it. */
export function relPath(p: unknown, cwd: string): string {
  const s = typeof p === "string" ? p : "";
  if (!s) return "";
  const base = cwd.endsWith("/") ? cwd : cwd + "/";
  // macOS reports /tmp, /var… as /private/tmp, /private/var… in tool input.
  for (const b of [base, "/private" + base]) if (s.startsWith(b)) return s.slice(b.length);
  return s;
}

export function isAgentTool(name: string): boolean {
  return name === "Task" || name === "Agent";
}

/** Tools never shown as cards (plumbing, not work). */
export function hiddenTool(name: string): boolean {
  return name === "ToolSearch";
}

const VERBS: Record<string, string> = {
  Bash: "Bash",
  BashOutput: "Bash output",
  KillShell: "Stop shell",
  Read: "Read",
  Write: "Write",
  Edit: "Edit",
  MultiEdit: "Edit",
  NotebookEdit: "Edit notebook",
  Grep: "Search",
  Glob: "Find files",
  WebFetch: "Fetch",
  WebSearch: "Web search",
  TodoWrite: "Update todos",
  Task: "Agent",
  Agent: "Agent",
  Skill: "Skill",
  ExitPlanMode: "Plan",
  AskUserQuestion: "Question",
  Workflow: "Workflow",
};

/** "Edit" + "src/app.ts" style title, from the tool name and its input. */
export function toolTitle(t: Pick<ToolRow, "name" | "input">, cwd: string): { verb: string; detail: string } {
  const i: Json = t.input ?? {};
  const name = t.name;
  if (name.startsWith("mcp__")) {
    const [, server = "", tool = ""] = name.split("__");
    return { verb: tool.replace(/_/g, " ") || name, detail: server };
  }
  const verb = VERBS[name] ?? name;
  let detail = "";
  switch (name) {
    case "Bash":
      detail = i.description || i.command || "";
      break;
    case "Read":
    case "Write":
    case "Edit":
    case "MultiEdit":
      detail = relPath(i.file_path, cwd);
      break;
    case "NotebookEdit":
      detail = relPath(i.notebook_path, cwd);
      break;
    case "Grep":
      detail = `${i.pattern ?? ""}${i.path ? `  in ${relPath(i.path, cwd)}` : ""}`;
      break;
    case "Glob":
      detail = i.pattern ?? "";
      break;
    case "WebFetch":
      detail = i.url ?? "";
      break;
    case "WebSearch":
      detail = i.query ?? "";
      break;
    case "TodoWrite":
      detail = Array.isArray(i.todos) ? `${i.todos.length} item${i.todos.length === 1 ? "" : "s"}` : "";
      break;
    case "Task":
    case "Agent":
      detail = [i.subagent_type, i.description].filter(Boolean).join(" · ");
      break;
    case "Skill":
      detail = i.skill ?? i.command ?? "";
      break;
    default: {
      const first = Object.values(i).find((v) => typeof v === "string");
      detail = typeof first === "string" ? first : "";
    }
  }
  return { verb, detail: String(detail).split("\n")[0] };
}

export interface DiffLine {
  kind: "add" | "del" | "ctx" | "hunk";
  text: string;
}

/** Diff of an Edit/Write/MultiEdit call: the CLI's structuredPatch when the
 *  result has one, else old → new from the input. */
export function toolDiff(t: ToolRow): DiffLine[] | null {
  const patch = t.meta?.structuredPatch;
  if (Array.isArray(patch) && patch.length) {
    const out: DiffLine[] = [];
    for (const h of patch) {
      out.push({ kind: "hunk", text: `@@ -${h.oldStart},${h.oldLines} +${h.newStart},${h.newLines} @@` });
      for (const l of (h.lines ?? []) as string[]) {
        const c = l[0];
        out.push({ kind: c === "+" ? "add" : c === "-" ? "del" : "ctx", text: l.slice(1) });
      }
    }
    return out;
  }
  const i = t.input ?? {};
  const pair = (a: string, b: string): DiffLine[] => [
    ...(a ? a.split("\n").map((text) => ({ kind: "del" as const, text })) : []),
    ...(b ? b.split("\n").map((text) => ({ kind: "add" as const, text })) : []),
  ];
  if (t.name === "Edit" && (typeof i.old_string === "string" || typeof i.new_string === "string")) {
    return pair(i.old_string ?? "", i.new_string ?? "");
  }
  if (t.name === "MultiEdit" && Array.isArray(i.edits)) {
    return i.edits.flatMap((e: Json, n: number) => [
      ...(n ? [{ kind: "hunk" as const, text: "…" }] : []),
      ...pair(e.old_string ?? "", e.new_string ?? ""),
    ]);
  }
  if (t.name === "Write" && typeof i.content === "string") return pair("", i.content);
  return null;
}

/** "claude-sonnet-5-5" -> "Sonnet 5.5". */
export function prettyModel(m: string | null | undefined): string {
  if (!m) return "Default model";
  const x = /claude-(\w+)-(\d+)-(\d+)/.exec(m);
  return x ? `${x[1][0].toUpperCase()}${x[1].slice(1)} ${x[2]}.${x[3]}` : m;
}

export function fmtTokens(n: number): string {
  if (n >= 1000) return `${(n / 1000).toFixed(n >= 100_000 ? 0 : 1)}k`;
  return String(n);
}

export function fmtDuration(ms: number): string {
  const s = Math.round(ms / 1000);
  if (s < 60) return `${s}s`;
  return `${Math.floor(s / 60)}m ${s % 60}s`;
}

export function ago(ms: number): string {
  const d = (Date.now() - ms) / 1000;
  if (d < 60) return "just now";
  if (d < 3600) return `${Math.floor(d / 60)}m ago`;
  if (d < 86400) return `${Math.floor(d / 3600)}h ago`;
  if (d < 86400 * 30) return `${Math.floor(d / 86400)}d ago`;
  return new Date(ms).toLocaleDateString();
}
