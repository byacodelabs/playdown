import { invoke } from "@tauri-apps/api/core";

export interface SysSample {
  cpu_busy: number | null;
  cores: number;
  mem_total: number | null;
  mem_used: number | null;
  pressure: "normal" | "warn" | "critical" | null;
}

const SYS_EVERY_MS = 2000;

/** Meter readings, taken only while something on screen shows them.
 *  Each view holds a lease (acquire...() returns its release); with no lease,
 *  or with the window hidden, no timer runs and nothing is read. */
class Meters {
  sys = $state<SysSample | null>(null);

  private sysLeases = 0;
  private sysTimer: ReturnType<typeof setInterval> | undefined;
  private sysWarmup: ReturnType<typeof setTimeout> | undefined;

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

  /** Start or stop the timer to match leases and window visibility. */
  sync() {
    this.syncSys();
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
