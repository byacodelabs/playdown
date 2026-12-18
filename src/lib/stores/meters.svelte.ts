import { invoke } from "@tauri-apps/api/core";
import { terminal } from "./terminal.svelte";
import { workspace } from "./workspace.svelte";
import { settings } from "./settings.svelte";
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

/** An agent and how Playdown can show its plan limits (agent_setup.rs). */
export interface Provider {
  id: "claude" | "codex";
  name: string;
  installed: boolean;
  logged_in: boolean | null;
  /** Who is signed in, when the agent says (Claude Code: the email). */
  account: string | null;
  /** Plan or sign-in kind: "max", "team", "ChatGPT", "API key". */
  plan: string | null;
  login_cmd: string | null;
  /** "bridge" = Connect edits the agent's settings, "auto" = read from its
   *  files once the Playdown setting is on. */
  limits: "bridge" | "auto";
  /** Claude Code's status line goes through pd-meter (Codex: see isConnected). */
  connected: boolean;
}

export interface CodexWindow {
  used_percentage: number;
  window_minutes: number | null;
  resets_at: number | null;
}

export interface CodexLimits {
  primary: CodexWindow | null;
  secondary: CodexWindow | null;
  updated_at: number;
}

/** One of the user's processes (procs.rs). */
export interface ProcRow {
  pid: number;
  /** Start time (epoch s): with pid, names this exact process. */
  started: number;
  name: string;
  app: string | null;
  /** Share of one core; null on the first reading. */
  cpu: number | null;
  mem: number;
  /** Playdown itself: never offered a kill. */
  own: boolean;
}

export type Health = "ok" | "warn" | "critical";

const SYS_EVERY_MS = 2000;
/** CPU history kept for the sparkline: two minutes at one reading per 2 s. */
const HISTORY = 60;
const AGENTS_EVERY_MS = 5000;
const PROCS_EVERY_MS = 3000;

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
  /** CPU busy share, oldest first (only while a view reads it). */
  cpuHistory = $state<number[]>([]);
  providers = $state<Provider[] | null>(null);
  providersBusy = $state(false);
  codex = $state<CodexLimits | null>(null);
  /** Top processes, while the folded list is open. */
  procs = $state<ProcRow[] | null>(null);
  procsSupported = $state(true);

  /** CPU averaged over the last ~10 s, so one busy moment does not turn
   *  the status chip red. */
  get cpuSmooth(): number | null {
    const h = this.cpuHistory.slice(-5);
    return h.length ? h.reduce((a, b) => a + b, 0) / h.length : null;
  }

  get cpuHealth(): Health {
    const c = this.cpuSmooth;
    return c == null ? "ok" : c >= 0.9 ? "critical" : c >= 0.7 ? "warn" : "ok";
  }

  /** macOS memory pressure when known (the system's own judgment: a full
   *  RAM is normal there), else how full it is. */
  get memHealth(): Health {
    const s = this.sys;
    if (s?.pressure) return s.pressure === "normal" ? "ok" : s.pressure;
    if (s?.mem_used == null || !s.mem_total) return "ok";
    const r = s.mem_used / s.mem_total;
    return r >= 0.95 ? "critical" : r >= 0.85 ? "warn" : "ok";
  }

  get health(): Health {
    const order: Health[] = ["ok", "warn", "critical"];
    return order[Math.max(order.indexOf(this.cpuHealth), order.indexOf(this.memHealth))];
  }

  /** Agents and their login / meter state; runs their status commands, so
   *  only on demand (the Meters view opening, Refresh, after Connect). */
  async loadProviders() {
    if (this.providersBusy) return;
    this.providersBusy = true;
    try {
      this.providers = await invoke<Provider[]>("agent_providers");
    } catch (e) {
      console.error("agent_providers failed:", e);
    } finally {
      this.providersBusy = false;
    }
  }

  /** Put the plan-limit meter into Claude Code's settings (or take it out). */
  async connectClaude(on: boolean) {
    this.providersBusy = true;
    try {
      this.providers = await invoke<Provider[]>("claude_meter_connect", { on });
    } finally {
      this.providersBusy = false;
    }
  }

  /** Codex needs nothing installed: connecting turns the reading of its
   *  session files on, after checking that it is signed in. */
  async connectCodex(on: boolean) {
    if (on) {
      await this.loadProviders();
      const p = this.providers?.find((x) => x.id === "codex");
      if (!p?.installed) throw new Error("Codex is not installed");
      if (p.logged_in === false) throw new Error("Codex is not logged in: log in first");
    } else {
      this.codex = null;
    }
    await settings.setCodexMeter(on);
  }

  isConnected(p: Provider): boolean {
    return p.id === "claude" ? p.connected : settings.codexMeter;
  }

  /** Installed agents whose account is connected, in a fixed order. */
  get accounts(): Provider[] {
    return (this.providers ?? []).filter((p) => p.installed && this.isConnected(p));
  }

  private procLeases = 0;
  private procTimer: ReturnType<typeof setInterval> | undefined;
  private procBusy = false;

  acquireProcs(): () => void {
    this.procLeases++;
    this.syncProcs();
    let released = false;
    return () => {
      if (released) return;
      released = true;
      this.procLeases--;
      this.syncProcs();
    };
  }

  private syncProcs() {
    const want = this.procLeases > 0 && this.visible();
    if (want && !this.procTimer) {
      void this.readProcs();
      this.procTimer = setInterval(() => void this.readProcs(), PROCS_EVERY_MS);
    } else if (!want && this.procTimer) {
      clearInterval(this.procTimer);
      this.procTimer = undefined;
    }
  }

  async readProcs() {
    if (this.procBusy) return;
    this.procBusy = true;
    try {
      const r = await invoke<{ supported: boolean; rows: ProcRow[] }>("top_processes", {
        by: settings.procsBy,
        limit: 10,
      });
      this.procsSupported = r.supported;
      this.procs = r.rows;
    } catch (e) {
      console.error("top_processes failed:", e);
    } finally {
      this.procBusy = false;
    }
  }

  /** SIGTERM (force: SIGKILL) to the process the row showed. */
  async kill(row: ProcRow, force: boolean) {
    await invoke("kill_process", { pid: row.pid, started: row.started, force });
    // Give it a moment to go, then show the list without it.
    setTimeout(() => void this.readProcs(), 700);
  }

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
    this.syncProcs();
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
      const codexOn = settings.codexMeter;
      const [agents, termMeters, codex] = await Promise.all([
        cwds.length ? invoke<AgentSession[]>("agent_usage", { cwds }) : Promise.resolve([]),
        ids.length ? invoke<TermMeter[]>("agent_meters", { ids }) : Promise.resolve([]),
        codexOn ? invoke<CodexLimits | null>("codex_limits") : Promise.resolve(null),
      ]);
      this.agents = agents;
      this.termMeters = termMeters;
      this.codex = codex;
      this.agentsAt = Date.now();
    } catch (e) {
      console.error("agent_usage failed:", e);
    } finally {
      this.agentBusy = false;
    }
  }

  private async readSys() {
    try {
      const s = await invoke<SysSample>("sys_sample");
      this.sys = s;
      if (s.cpu_busy != null) this.cpuHistory = [...this.cpuHistory.slice(1 - HISTORY), s.cpu_busy];
    } catch (e) {
      console.error("sys_sample failed:", e);
    }
  }
}

export const meters = new Meters();

if (typeof document !== "undefined") {
  document.addEventListener("visibilitychange", () => meters.sync());
}
