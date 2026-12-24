// Paired devices and the pairing window. Both belong to the companion
// (playdown-remote): this is what Settings shows of them, and what a person
// decides here. Commands go to the companion Playdown started, over its
// stdin (`remote_companion_cmd`); what it says comes back as `remote://event`
// lines. The shapes are in playdown-remote's README, "Supervisor protocol".

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export type Access = "full" | "view";

export interface PairedDevice {
  id: string;
  name: string;
  /** A browser comes in over the HTTPS address, an app by address. */
  kind: "browser" | "app";
  platform: string;
  access: Access;
  /** Unix seconds. */
  created: number;
  seen: number;
  /** How it last came in: "https", "tailscale", "lan", or "" when it never did. */
  via: string;
  online: boolean;
}

/** An app that asks to be let in, waiting for a yes or a no. */
export interface PairRequest {
  pid: number;
  name: string;
  platform: string;
  via: string;
  /** False over Wi-Fi: what the app sends can be read on the network. */
  encrypted: boolean;
  /** Six digits, the same on the device's screen. */
  confirm: string;
}

export interface PairWindow {
  /** Unix seconds. */
  expires: number;
  /** For a browser: only while the HTTPS address is up. */
  browser: { code: string; url: string; qr: string | null } | null;
  /** For an app: only from a companion that can pair one. */
  app: { code: string; qr: string | null; addrs: { addr: string; kind: string }[] } | null;
}

export interface Https {
  state: "off" | "starting" | "ready" | "error";
  url?: string;
  error?: string;
  hint?: string;
}

/** Why the window is closed: by the companion, or because it stopped. */
export type Closed = "closed" | "expired" | "locked" | "gone";

const text = (v: unknown, or = "") => (typeof v === "string" ? v : or);

class Pairing {
  /** The HTTPS address; null until the companion said. */
  https = $state<Https | null>(null);
  devices = $state<PairedDevice[]>([]);
  /** Why the list is not in its file, while it is not: until it is, a
   *  restart of the companion undoes a removal. */
  unsaved = $state<string | null>(null);
  window = $state<PairWindow | null>(null);
  request = $state<PairRequest | null>(null);
  closed = $state<Closed | null>(null);
  /** How the last request ended, for a line in the dialog. */
  last = $state<{ end: string; name: string } | null>(null);
  error = $state("");

  /** One line the companion printed. */
  on(line: string) {
    let p: Record<string, any>;
    try {
      p = JSON.parse(line);
    } catch {
      return;
    }
    switch (p.event) {
      case "https":
        this.https = { state: p.state, url: p.url, error: p.error, hint: p.hint };
        break;
      case "devices":
        this.devices = Array.isArray(p.devices) ? p.devices.map(device) : [];
        this.unsaved = p.saved === false ? text(p.error, "it could not be written") : null;
        break;
      case "pairing":
        if (p.open === true) {
          this.closed = null;
          this.window = {
            expires: Number(p.expires) || 0,
            browser: typeof p.code === "string" ? { code: p.code, url: text(p.url), qr: p.qr ?? null } : null,
            app: p.app
              ? { code: text(p.app.code), qr: p.app.qr ?? null, addrs: Array.isArray(p.app.addrs) ? p.app.addrs : [] }
              : null,
          };
        } else {
          this.window = null;
          this.request = null;
          this.closed = (p.reason as Closed) ?? "closed";
        }
        break;
      case "request":
        if (typeof p.end === "string") {
          const asked = this.request && this.request.pid === p.pid ? this.request : null;
          this.last = { end: p.end, name: asked?.name ?? "" };
          if (asked) this.request = null;
        } else {
          this.request = {
            pid: Number(p.pid),
            name: text(p.name, "Unnamed device"),
            platform: text(p.platform),
            via: text(p.via, "lan"),
            encrypted: p.encrypted === true,
            confirm: text(p.confirm),
          };
        }
        break;
    }
  }

  /** The companion stopped: nothing of this is true any more. */
  gone() {
    if (this.window) this.closed = "gone";
    this.window = null;
    this.request = null;
    this.https = null;
    this.devices = [];
    this.unsaved = null;
  }

  #send(cmd: Record<string, unknown>) {
    return invoke("remote_companion_cmd", { cmd });
  }

  /** Ask the companion to say everything again (Settings was just opened). */
  refresh() {
    return this.#send({ cmd: "state" }).catch(() => {
      /* no companion right now */
    });
  }

  async open() {
    this.error = "";
    this.closed = null;
    this.last = null;
    try {
      await this.#send({ cmd: "pair", open: true });
    } catch (e) {
      this.error = String(e);
    }
  }

  close() {
    return this.#send({ cmd: "pair", open: false }).catch(() => {});
  }

  async decide(approve: boolean, access: Access) {
    const r = this.request;
    if (!r) return;
    try {
      await this.#send({ cmd: "decide", pid: r.pid, approve, access });
    } catch (e) {
      this.error = String(e);
    }
  }

  setAccess = (id: string, access: Access) => this.#send({ cmd: "access", id, access });
  revoke = (id: string) => this.#send({ cmd: "revoke", id });
  rename = (id: string, name: string) => this.#send({ cmd: "rename", id, name });
}

function device(d: Record<string, any>): PairedDevice {
  return {
    id: text(d.id),
    name: text(d.name, "Unnamed device"),
    // A companion from before apps lists browsers only, all of them allowed everything.
    kind: d.kind === "app" ? "app" : "browser",
    platform: text(d.platform),
    access: d.access === "view" ? "view" : "full",
    created: Number(d.created) || 0,
    seen: Number(d.seen) || 0,
    via: text(d.via),
    online: d.online === true,
  };
}

export const pairing = new Pairing();

void listen<string>("remote://event", (e) => pairing.on(e.payload));
void listen("remote://companion-exit", () => pairing.gone());

/** `482913` → `482 913` */
export const groupDigits = (s: string) => (s.length === 6 ? `${s.slice(0, 3)} ${s.slice(3)}` : s);
