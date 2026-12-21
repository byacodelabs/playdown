// Workflow tool calls: a run of background agents grouped in phases.
//
// Live, the CLI reports a run with task_* system events on the Workflow call
// (`task_type: "local_workflow"`): `workflow_progress` is a full snapshot of
// the phases and agents (sent when an agent starts or ends), and
// `workflow_agent_tool_calls` / `usage` tick in between. What an agent is
// doing right now, and a run's state after a resume, are read from the files
// Claude Code writes for the run (claude_workflow_read in claude_history.rs).
//
// The Bash calls a workflow's agents make are reported too, with
// `owned_by_subagent: true`; those are not rows of this chat.

import type { Json } from "./protocol";

export interface WfStep {
  tool: string;
  text: string;
}

export interface WfAgent {
  index: number;
  label: string;
  phaseIndex?: number;
  phase?: string;
  agentId?: string;
  /** Agent type (qa-engineer, …), when the workflow gave one. */
  type?: string;
  state: string;
  tokens?: number;
  toolCalls?: number;
  ms?: number;
  startedAt?: number;
  result?: string;
  /** Newest steps (oldest first), read from the agent's transcript. */
  steps?: WfStep[];
  /** Every step, once asked for ("Show all steps"). */
  allSteps?: WfStep[];
  allTruncated?: boolean;
  /** "Show all steps" could not be read. */
  allError?: boolean;
}

export interface WfPhase {
  index: number;
  title: string;
}

export interface WfState {
  taskId?: string;
  runId?: string;
  name?: string;
  description?: string;
  /** running | completed | failed | stopped | killed | unknown */
  status: string;
  phases: WfPhase[];
  agents: WfAgent[];
  tokens?: number;
  toolUses?: number;
  startedAt?: number;
  endedAt?: number;
  ms?: number;
  /** Filled from the run's files (resume). */
  loaded?: boolean;
  /** Seen from its events in this session (not only read back from history). */
  live?: boolean;
}

const ENDED = new Set(["done", "completed", "failed", "error", "stopped", "killed", "cancelled", "skipped"]);
const FAILED = new Set(["failed", "error", "killed"]);

export const newWorkflow = (status = "running"): WfState => ({ status, phases: [], agents: [] });

export const agentRunning = (a: WfAgent): boolean => !ENDED.has(a.state);
export const agentFailed = (a: WfAgent): boolean => FAILED.has(a.state);
export const wfRunning = (wf: WfState | undefined): boolean => wf?.status === "running";

const num = (v: unknown): number | undefined => (typeof v === "number" && isFinite(v) ? v : undefined);
const str = (v: unknown): string | undefined => (typeof v === "string" && v ? v : undefined);

function agentOf(e: Json, prev?: WfAgent): WfAgent {
  return {
    index: num(e.index) ?? prev?.index ?? 0,
    label: str(e.label) ?? prev?.label ?? "Agent",
    phaseIndex: num(e.phaseIndex) ?? prev?.phaseIndex,
    phase: str(e.phaseTitle) ?? prev?.phase,
    agentId: str(e.agentId) ?? prev?.agentId,
    type: (e.agentType !== "workflow-subagent" ? str(e.agentType) : undefined) ?? prev?.type,
    state: str(e.state) ?? prev?.state ?? "start",
    tokens: num(e.tokens) ?? prev?.tokens,
    toolCalls: num(e.toolCalls) ?? prev?.toolCalls,
    ms: num(e.durationMs) ?? prev?.ms,
    startedAt: num(e.startedAt) ?? prev?.startedAt,
    result: str(e.resultPreview) ?? prev?.result,
    steps: prev?.steps,
    allSteps: prev?.allSteps,
    allTruncated: prev?.allTruncated,
    allError: prev?.allError,
  };
}

/** A `workflow_progress` snapshot: the phases and every agent so far. */
export function applyProgress(wf: WfState, list: Json[]) {
  const phases: WfPhase[] = [];
  const agents: WfAgent[] = [];
  for (const e of list) {
    if (e?.type === "workflow_phase") phases.push({ index: num(e.index) ?? phases.length + 1, title: str(e.title) ?? `Phase ${phases.length + 1}` });
    else if (e?.type === "workflow_agent") {
      const prev = wf.agents.find((a) => (e.agentId && a.agentId === e.agentId) || a.index === e.index);
      agents.push(agentOf(e, prev));
    }
  }
  if (phases.length) wf.phases = phases;
  if (agents.length) wf.agents = agents;
}

/** Tool-call counts between snapshots: `[{ index, toolCalls }]`. */
export function applyToolCalls(wf: WfState, list: Json[]) {
  for (const e of list) {
    const a = wf.agents.find((x) => x.index === e?.index);
    const n = num(e?.toolCalls);
    if (a && n !== undefined) a.toolCalls = Math.max(a.toolCalls ?? 0, n);
  }
}

/** What claude_workflow_read returned. */
export interface WfDisk {
  journal: Json[];
  meta: Record<string, Json>;
  summary: Json | null;
  steps: { agentId: string; count: number; steps: WfStep[]; truncated: boolean }[];
}

/** Fill a run from its files: the end-of-run summary when there is one, else
 *  the journal. Live state (from events) is kept unless `rebuild`. */
export function applyDisk(wf: WfState, d: WfDisk, rebuild: boolean) {
  const s = d.summary;
  if (rebuild || !wf.agents.length) {
    if (s && Array.isArray(s.workflowProgress)) {
      applyProgress(wf, s.workflowProgress);
    } else if (d.journal.length) {
      const agents: WfAgent[] = [];
      const titles: string[] = [];
      for (const j of d.journal) {
        const id = str(j.agentId);
        if (j.type === "started") {
          const phase = str(j.phase);
          if (phase && !titles.includes(phase)) titles.push(phase);
          agents.push({ index: agents.length + 1, label: str(j.label) ?? "Agent", agentId: id, phase, phaseIndex: phase ? titles.indexOf(phase) + 1 : undefined, state: "start" });
        } else if (j.type === "result") {
          const a = [...agents].reverse().find((x) => x.agentId === id);
          if (a) {
            // `result` is the agent's final text, or `{ status, summary }`.
            const r = j.result;
            a.state = r?.status === "failed" || r?.status === "error" ? "failed" : "done";
            a.result = (typeof r === "string" ? str(r) : str(r?.summary)) ?? a.result;
          }
        }
      }
      wf.agents = agents;
      if (!wf.phases.length) wf.phases = titles.map((title, n) => ({ index: n + 1, title }));
    }
  }
  if (s) {
    wf.status = str(s.status) ?? wf.status;
    wf.name ??= str(s.workflowName);
    wf.tokens = num(s.totalTokens) ?? wf.tokens;
    wf.toolUses = num(s.totalToolCalls) ?? wf.toolUses;
    wf.ms = num(s.durationMs) ?? wf.ms;
    wf.startedAt ??= num(s.startTime);
  }
  for (const a of wf.agents) {
    const m = a.agentId ? d.meta[a.agentId] : undefined;
    if (m) {
      // "workflow-subagent" is the default, not a type the workflow chose.
      if (m.agentType !== "workflow-subagent") a.type ??= str(m.agentType);
      a.phase ??= str(m.workflowPhase);
    }
  }
  for (const st of d.steps) {
    const a = wf.agents.find((x) => x.agentId === st.agentId);
    if (a && st.steps.length) a.steps = st.steps;
  }
  wf.loaded = true;
}

export type PhaseState = "done" | "now" | "todo" | "skipped" | "failed" | "stopped";

/** Each phase with its state, the phase in progress, and the next one. */
export function phaseView(wf: WfState): { phases: { title: string; state: PhaseState }[]; current: number; next?: string } {
  const ended = !wfRunning(wf);
  const phases = wf.phases.map((p) => {
    const mine = wf.agents.filter((a) => (a.phaseIndex !== undefined ? a.phaseIndex === p.index : a.phase === p.title));
    let state: PhaseState;
    if (mine.some(agentRunning)) state = wf.status === "running" ? "now" : "failed";
    else if (mine.length) state = mine.some(agentFailed) ? "failed" : mine.some((a) => a.state === "stopped") ? "stopped" : "done";
    else state = ended ? "skipped" : "todo";
    return { title: p.title, state };
  });
  let current = phases.findIndex((p) => p.state === "now");
  if (current < 0) {
    for (let n = phases.length - 1; n >= 0; n--) {
      if (phases[n].state === "done" || phases[n].state === "failed") {
        current = n;
        break;
      }
    }
  }
  const next = current >= 0 && !ended ? phases.slice(current + 1).find((p) => p.state === "todo")?.title : undefined;
  return { phases, current, next };
}

/** The step to show on an agent's row: what it is doing, or how it ended. */
export function agentLine(a: WfAgent): string {
  if (agentRunning(a)) return a.steps?.length ? a.steps[a.steps.length - 1].text : "Starting…";
  const word = agentFailed(a) ? "Failed" : a.state === "stopped" || a.state === "killed" ? "Stopped" : "Done";
  return a.result ? `${word}: ${a.result.split("\n")[0]}` : word;
}

/** A task that ended, as one line: `Command "go test" finished`. */
export interface TaskLine {
  what: "Workflow" | "Command" | "Agent" | "Task";
  name: string;
  ok: boolean;
  /** Outcome word: finished, failed, stopped, or "Exit code N". */
  end: string;
}

export function taskLine(summary: string, status?: string): TaskLine {
  const s = summary.trim();
  let m: RegExpExecArray | null;
  if ((m = /^Background command "([\s\S]+)" completed(?: \(exit code (\d+)\))?$/.exec(s))) {
    const ok = !m[2] || m[2] === "0";
    return { what: "Command", name: m[1], ok, end: ok ? "finished" : `Exit code ${m[2]}` };
  }
  if ((m = /^Background command "([\s\S]+)" failed with exit code (\d+)$/.exec(s))) return { what: "Command", name: m[1], ok: false, end: `Exit code ${m[2]}` };
  if ((m = /^Dynamic workflow "([\s\S]+)" (completed|failed|was stopped|stopped|was killed)/.exec(s))) {
    const ok = m[2] === "completed";
    return { what: "Workflow", name: m[1], ok, end: ok ? "completed" : m[2].replace("was ", "") };
  }
  if ((m = /^Agent "([\s\S]+)" (finished|completed|failed|was stopped|stopped)/.exec(s))) {
    const ok = m[2] === "finished" || m[2] === "completed";
    return { what: "Agent", name: m[1], ok, end: ok ? "finished" : m[2].replace("was ", "") };
  }
  const ok = !status || status === "completed";
  return { what: "Task", name: s, ok, end: ok ? "" : status ?? "" };
}

const k = (n: number) => (n >= 1e6 ? `${(n / 1e6).toFixed(1)}M` : n >= 1000 ? `${Math.round(n / 1000)}k` : String(n));
export const fmtTokens = k;

/** "48 tools · 212k tok · 13m" */
export function agentNumbers(a: WfAgent, now: number, short = true): string {
  const parts: string[] = [];
  if (a.toolCalls) parts.push(`${a.toolCalls} tool${a.toolCalls === 1 ? "" : "s"}`);
  if (a.tokens) parts.push(`${k(a.tokens)} ${short ? "tok" : "tokens"}`);
  const ms = a.ms ?? (a.startedAt && agentRunning(a) ? now - a.startedAt : undefined);
  if (ms && ms >= 1000) parts.push(shortDuration(ms));
  return parts.join(" · ");
}

export function shortDuration(ms: number): string {
  const s = Math.round(ms / 1000);
  if (s < 60) return `${s}s`;
  const m = Math.floor(s / 60);
  if (m < 60) return `${m}m`;
  return `${Math.floor(m / 60)}h ${m % 60}m`;
}
