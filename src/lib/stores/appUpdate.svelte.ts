// Settings > General > Updates. GitHub is asked only on a click; Playdown
// checks nothing on its own. Kept in a store so that an install goes on, and
// "Restart" stays offered, when Settings is closed and opened again.

import { invoke } from "@tauri-apps/api/core";
import { getVersion } from "@tauri-apps/api/app";
import { confirm } from "@tauri-apps/plugin-dialog";
import { groups } from "./groups.svelte";
import { terminal } from "./terminal.svelte";
import { ui } from "./ui.svelte";

class AppUpdate {
  version = $state("");
  /** A newer release, and how this copy gets it (see app_update.rs). */
  found = $state<{ latest: string; way: "install" | "command" | "page" } | null>(null);
  /** Installed on disk; this process is still the old one. */
  installed = $state("");
  checking = $state(false);
  installing = $state(false);
  error = $state("");

  async loadVersion() {
    this.version ||= await getVersion().catch(() => "");
  }

  async check() {
    this.checking = true;
    this.error = "";
    try {
      const r = await invoke<{ latest: string; newer: boolean; way: "install" | "command" | "page" }>("app_update_check");
      this.found = r.newer ? r : null;
      if (!r.newer) ui.flash(`Playdown is up to date (v${this.version || r.latest}).`, "ok", 3000);
    } catch (e) {
      this.error = `Could not check for an update: ${e}`;
    } finally {
      this.checking = false;
    }
  }

  async install() {
    this.installing = true;
    this.error = "";
    try {
      this.installed = await invoke<string>("app_update_install");
      this.found = null;
    } catch (e) {
      this.error = `Update failed: ${e}`;
    } finally {
      this.installing = false;
    }
  }

  async restart() {
    const n = terminal.sessions.length;
    const lost = [
      n ? `${n === 1 ? "1 terminal" : `${n} terminals`} in this window, with any agent running there, will be closed.` : "",
      groups.anyDirty ? "Unsaved changes will be lost." : "",
    ].filter(Boolean);
    const ok = await confirm(["Every Playdown window closes and Playdown opens again.", ...lost].join("\n\n"), {
      title: `Restart into v${this.installed}?`,
      kind: lost.length ? "warning" : "info",
      okLabel: "Restart",
    });
    if (ok) await invoke("app_update_restart");
  }
}

export const appUpdate = new AppUpdate();
