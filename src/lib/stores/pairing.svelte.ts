// Pairing a phone or tablet. The companion
// (playdown-remote) owns the one-time code and the device list; this is what
// the Settings dialog shows of them. Lines arrive as `bridge://pair` events.

import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export interface PairedDevice {
  id: string;
  name: string;
  platform: string;
  access: "full" | "view";
  created: number;
  last_seen: number;
  via: string;
  online: boolean;
}

export interface PairRequest {
  pid: number;
  deviceName: string;
  platform: string;
  via: string;
  encrypted: boolean;
  /** Six digits, the same on the device's screen. */
  confirm: string;
}

/** Why a window ended without a device being added. */
export type PairEnd = "approved" | "denied" | "expired" | "timeout" | "cancelled" | "device_left" | "companion_gone";

class Pairing {
  devices = $state<PairedDevice[]>([]);
  /** The window: set by `pair_code`, cleared by `pair_end`. */
  code = $state<{ code: string; expiresAt: number; qrSvg: string | null; addrs: { addr: string; kind: string }[]; name: string } | null>(null);
  request = $state<PairRequest | null>(null);
  ended = $state<PairEnd | null>(null);
  error = $state("");

  #un: UnlistenFn | null = null;
  #users = 0;

  /** Start listening (reference-counted: Settings and the dialog both call it). */
  async use(): Promise<() => void> {
    this.#users++;
    if (!this.#un) {
      const un = await listen<Record<string, any>>("bridge://pair", (e) => this.#on(e.payload));
      // Another caller may have finished first.
      if (this.#users > 0 && !this.#un) this.#un = un;
      else un();
    }
    void this.refresh();
    return () => {
      if (--this.#users === 0) {
        this.#un?.();
        this.#un = null;
      }
    };
  }

  #on(p: Record<string, any>) {
    switch (p.op) {
      case "devices":
        this.devices = Array.isArray(p.devices) ? p.devices : [];
        break;
      case "pair_code":
        this.ended = null;
        this.request = null;
        this.code = {
          code: String(p.code ?? ""),
          expiresAt: Date.now() + (Number(p.ttl) || 300) * 1000,
          qrSvg: typeof p.qr_svg === "string" ? p.qr_svg : null,
          addrs: Array.isArray(p.addrs) ? p.addrs : [],
          name: String(p.name ?? ""),
        };
        break;
      case "pair_request":
        this.request = {
          pid: Number(p.pid),
          deviceName: String(p.deviceName ?? "Unnamed device"),
          platform: String(p.platform ?? ""),
          via: String(p.via ?? "lan"),
          encrypted: p.encrypted === true,
          confirm: String(p.confirm ?? ""),
        };
        break;
      case "pair_end":
        this.ended = (p.reason as PairEnd) ?? "cancelled";
        this.code = null;
        this.request = null;
        break;
    }
  }

  async refresh() {
    try {
      const d = await invoke<PairedDevice[]>("devices_get");
      if (Array.isArray(d)) this.devices = d;
    } catch {
      /* no companion yet */
    }
  }

  async open() {
    this.error = "";
    this.ended = null;
    this.code = null;
    this.request = null;
    try {
      await invoke("pair_open");
    } catch (e) {
      this.error = String(e);
    }
  }

  async cancel() {
    this.code = null;
    this.request = null;
    await invoke("pair_cancel").catch(() => {});
  }

  async decide(approve: boolean, access: "full" | "view") {
    const r = this.request;
    if (!r) return;
    try {
      await invoke("pair_decide", { pid: r.pid, approve, access });
    } catch (e) {
      this.error = String(e);
    }
  }

  revoke = (id: string) => invoke("device_revoke", { id });
  rename = (id: string, name: string) => invoke("device_rename", { id, name });
}

export const pairing = new Pairing();

/** `482913` → `482 913` */
export const groupDigits = (s: string) => (s.length === 6 ? `${s.slice(0, 3)} ${s.slice(3)}` : s);

/** A QR that came from another process is shown as an image, never as markup. */
export const svgDataUri = (svg: string) => `data:image/svg+xml;base64,${btoa(unescape(encodeURIComponent(svg)))}`;
