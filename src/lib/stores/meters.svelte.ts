import { invoke } from "@tauri-apps/api/core";
import { terminal } from "./terminal.svelte";
import { workspace } from "./workspace.svelte";
import { splitRemote } from "../tauri/fs";

export interface SysSample {
  cpu_busy: number | null;
  cores: number;
  mem_total: number | null;
  mem_used: number | null;
  pressure: "normal" | "warn" | "critical" | null;
}

export interface AgentSession {
  session_id: string;
  cwd: string;
  model: string | null;
  context_tokens: number | null;
  input: number;
  output: number;
  cache_read: number;
  cache_write: number;
  cost_usd: number | null;
  limit: { kind: string; resets_at: number } | null;
  last_activity: number | null;
}

export interface LimitWindow {
  used_percentage: number;
  resets_at: number | null;
}

/** What Claude Code's status line last reported in one terminal (opt-in
 *  bridge, see meter_bridge.rs). */
export interface TermMeter {
  id: string;
  session_id: string | null;
  model: string | null;
  context_size: number | null;
  context_used: number | null;
  five_hour: LimitWindow | null;
  seven_day: LimitWindow | null;
  cost_usd: number | null;
  updated_at: number;
}

const SYS_EVERY_MS = 2000;
const AGENTS_EVERY_MS = 5000;

/** Local folders whose Claude Code sessions are worth reading: each local
 *  terminal's start folder (a worktree, say) and the open folder. */
export function agentFolders(): string[] {
  const out = new Set<string>();
  for (const s of terminal.sessions) {
    if (s.server) continue;
    const dir = s.cwd ?? workspace.root;
    if (dir && !splitRemote(dir)) out.add(dir);
  }
  if (workspace.root && !splitRemote(workspace.root)) out.add(workspace.root);
  return [...out];
}

/** Meter readings, taken only while something on screen shows them.
 *  Each view holds a lease (acquire...() returns its release); with no lease,
 *  or with the window hidden, no timer runs and nothing is read. */
class Meters {
  sys = $state<SysSample | null>(null);
  agents = $state<AgentSession[]>([]);
  termMeters = $state<TermMeter[]>([]);
  /** When agents was last read (ms), 0 = not yet. */
  agentsAt = $state(0);

  private sysLeases = 0;
  private sysTimer: ReturnType<typeof setInterval> | undefined;
  private sysWarmup: ReturnType<typeof setTimeout> | undefined;
  private agentLeases = 0;
  private agentTimer: ReturnType<typeof setInterval> | undefined;
  private agentBusy = false;

  acquireSys(): () => void {
    this.sysLeases++;
    this.syncSys();
    let released = false;
    return () => {
      if (released) return;
      released = true;
      this.sysLeases--;
      this.syncSys();
    };
  }

  acquireAgents(): () => void {
    this.agentLeases++;
    this.syncAgents();
    let released = false;
    return () => {
      if (released) return;
      released = true;
      this.agentLeases--;
      this.syncAgents();
    };
  }

  /** Start or stop the timers to match leases and window visibility. */
  sync() {
    this.syncSys();
    this.syncAgents();
  }

  private visible(): boolean {
    return typeof document === "undefined" || document.visibilityState === "visible";
  }

  private syncSys() {
    const want = this.sysLeases > 0 && this.visible();
    if (want && !this.sysTimer) {
      void this.readSys();
      // CPU share needs two readings; take the second soon so the first
      // number shows up without waiting a full period.
      this.sysWarmup = setTimeout(() => void this.readSys(), 400);
      this.sysTimer = setInterval(() => void this.readSys(), SYS_EVERY_MS);
    } else if (!want && this.sysTimer) {
      clearInterval(this.sysTimer);
      clearTimeout(this.sysWarmup);
      this.sysTimer = undefined;
    }
  }

  private syncAgents() {
    const want = this.agentLeases > 0 && this.visible();
    if (want && !this.agentTimer) {
      void this.readAgents();
      this.agentTimer = setInterval(() => void this.readAgents(), AGENTS_EVERY_MS);
    } else if (!want && this.agentTimer) {
      clearInterval(this.agentTimer);
      this.agentTimer = undefined;
    }
  }

  private async readAgents() {
    // A slow disk must not stack calls on top of each other.
    if (this.agentBusy) return;
    const cwds = agentFolders();
    const ids = terminal.sessions.filter((s) => !s.server).map((s) => s.id);
    this.agentBusy = true;
    try {
      const [agents, termMeters] = await Promise.all([
        cwds.length ? invoke<AgentSession[]>("agent_usage", { cwds }) : Promise.resolve([]),
        ids.length ? invoke<TermMeter[]>("agent_meters", { ids }) : Promise.resolve([]),
      ]);
      this.agents = agents;
      this.termMeters = termMeters;
      this.agentsAt = Date.now();
    } catch (e) {
      console.error("agent_usage failed:", e);
    } finally {
      this.agentBusy = false;
    }
  }

  private async readSys() {
    try {
      this.sys = await invoke<SysSample>("sys_sample");
    } catch (e) {
      console.error("sys_sample failed:", e);
    }
  }
}

export const meters = new Meters();

if (typeof document !== "undefined") {
  document.addEventListener("visibilitychange", () => meters.sync());
}
