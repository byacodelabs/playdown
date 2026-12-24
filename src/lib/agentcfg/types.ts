// What `agentcfg_scan` returns (src-tauri/src/agentcfg/mod.rs).

export type Kind = "skills" | "rules" | "subagents";
export type CellState = "on" | "off" | "differs" | "unknown";

export interface AgentInfo {
  id: string;
  name: string;
  /** Its config folder exists, or its command was found. */
  present: boolean;
  dir: string;
  /** Why this agent's rules cannot be changed from here, if so. */
  rules_locked: string | null;
}

export interface Cell {
  state: CellState;
  /** "claude": OpenCode gets the rule from Claude Code's file. */
  via: string | null;
  locked: string | null;
}

export interface Place {
  path: string;
  /** The real folder, when `path` is a link. */
  link_to: string | null;
  broken: boolean;
  /** 0 = the row's main version; other numbers have different content. */
  variant: number;
  /** Rule: the heading's line in the file (1-based). */
  line: number | null;
  note: string | null;
}

export interface Source {
  kind: "skills-cli" | "plugin" | "synced";
  label: string;
}

export interface Row {
  id: string;
  name: string;
  description: string;
  /** One per agent, in the order of `Scan.agents`. */
  cells: Cell[];
  places: Place[];
  source: Source | null;
  /** Why the row is only shown. */
  read_only: string | null;
  /** Rule: the section text. Subagent: the start of its prompt. */
  body: string | null;
}

export interface Note {
  kind: Kind;
  agent: string | null;
  text: string;
}

export interface Extra {
  kind: Kind;
  agent: string | null;
  text: string;
  path: string;
}

export interface Scan {
  /** False on Windows. */
  supported: boolean;
  /** The stand-in home folder of a debug build. */
  sandbox: string | null;
  home: string;
  root: string | null;
  agents: AgentInfo[];
  skills: Row[];
  rules: Row[];
  subagents: Row[];
  notes: Note[];
  extras: Extra[];
}
