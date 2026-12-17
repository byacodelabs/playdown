import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { terminal } from "./terminal.svelte";
import { ui } from "./ui.svelte";
import { IS_MAC } from "./keymap.svelte";

interface KeepAwakeState {
  supported: boolean;
  on: boolean;
  display: boolean;
  until: number | null;
}

/** "agents": on while any terminal is working, off a while after the last
 *  one stops. Otherwise a fixed time (minutes) or until turned off. */
export type AwakeMode = "off" | "agents" | "until-off" | number;

/** After the last agent stops, stay awake this long (a follow-up prompt
 *  often comes right after). */
const AGENT_GRACE_MS = 5 * 60_000;

/** Keep the Mac out of idle sleep during long runs (macOS, see keep_awake.rs). */
class KeepAwake {
  mode = $state<AwakeMode>("off");
  /** The screen is kept on too. */
  display = $state(false);
  /** Unix ms when a timed session ends. */
  until = $state<number | null>(null);
  /** The assertion is held right now ("agents" mode holds it only while needed). */
  held = $state(false);
  private graceTimer: ReturnType<typeof setTimeout> | undefined;

  get supported(): boolean {
    return IS_MAC;
  }

  private async apply(on: boolean, minutes: number | null) {
    try {
      const s = await invoke<KeepAwakeState>("keep_awake_set", { on, minutes, display: this.display });
      this.held = s.on;
      this.until = s.until ? s.until * 1000 : null;
    } catch (e) {
      this.mode = "off";
      this.held = false;
      ui.flash(`Keep awake failed: ${String(e)}`);
    }
  }

  async set(mode: AwakeMode) {
    clearTimeout(this.graceTimer);
    this.mode = mode;
    if (mode === "off") await this.apply(false, null);
    else if (mode === "until-off") await this.apply(true, null);
    else if (typeof mode === "number") await this.apply(true, mode);
    else {
      // Drop a timed session first: from now on the agents decide.
      if (this.held) await this.apply(false, null);
      this.syncAgents();
    }
  }

  async setDisplay(on: boolean) {
    this.display = on;
    // Re-take the assertion with the new screen choice, keeping the end time.
    if (!this.held) return;
    const left = this.until ? Math.max(1, Math.round((this.until - Date.now()) / 60_000)) : null;
    await this.apply(true, left);
  }

  toggle() {
    void this.set(this.mode === "off" ? "until-off" : "off");
  }

  /** "agents" mode: follow the terminals' working state. */
  syncAgents() {
    if (this.mode !== "agents") return;
    const working = terminal.sessions.some((s) => s.status === "working");
    if (working) {
      clearTimeout(this.graceTimer);
      this.graceTimer = undefined;
      if (!this.held) void this.apply(true, null);
    } else if (this.held && !this.graceTimer) {
      this.graceTimer = setTimeout(() => {
        this.graceTimer = undefined;
        if (this.mode === "agents") void this.apply(false, null);
      }, AGENT_GRACE_MS);
    }
  }
}

export const keepAwake = new KeepAwake();

// A timed session ended in the backend.
void listen<KeepAwakeState>("keep-awake://changed", (e) => {
  keepAwake.held = e.payload.on;
  if (!e.payload.on && typeof keepAwake.mode === "number") keepAwake.mode = "off";
  keepAwake.until = null;
});
