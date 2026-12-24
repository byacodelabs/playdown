import { invoke } from "@tauri-apps/api/core";
import { workspace } from "../stores/workspace.svelte";
import type { Kind, Scan } from "./types";

/** State of the Agent setup tab. It lives outside the pane so the chosen
 *  scope, kind and open rows survive switching to another tab and back. */
class AgentCfg {
  scan = $state<Scan | null>(null);
  scope = $state<"global" | "project">("global");
  kind = $state<Kind>("skills");
  /** Also show agents that were not found on this computer. */
  showAll = $state(false);
  /** Show the skills that Claude Code manages itself. */
  showManaged = $state(false);
  loading = $state(false);
  error = $state("");
  /** Rows with their details open, as "<kind>:<row id>". */
  open = $state<Record<string, boolean>>({});

  private seq = 0;

  /** The open folder, when its files are on this computer. */
  get projectRoot(): string | null {
    return workspace.root && !workspace.host ? workspace.root : null;
  }

  /** Read the files again. There is no cache and no watcher: this runs when
   *  the tab opens, when the scope changes and on Refresh. */
  async load() {
    if (this.scope === "project" && !this.projectRoot) this.scope = "global";
    const seq = ++this.seq;
    this.loading = true;
    this.error = "";
    try {
      const root = this.scope === "project" ? this.projectRoot : null;
      const scan = await invoke<Scan>("agentcfg_scan", { root });
      // A newer request (scope switched meanwhile) wins.
      if (seq === this.seq) this.scan = scan;
    } catch (e) {
      if (seq === this.seq) this.error = String(e);
    } finally {
      if (seq === this.seq) this.loading = false;
    }
  }

  setScope(scope: "global" | "project") {
    if (scope === this.scope) return;
    this.scope = scope;
    void this.load();
  }

  toggleRow(key: string) {
    this.open = { ...this.open, [key]: !this.open[key] };
  }
}

export const agentcfg = new AgentCfg();
