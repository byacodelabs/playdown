// The connection from the tablet app to one computer's playdown-remote.
//
// One WebSocket per computer. In the Android app it is opened from Rust
// (tauri-plugin-websocket): a WebView WebSocket is blocked on a release build
// for plain ws:// (cleartext), which is what a LAN / Tailscale address is.
// In a plain browser (development, Playwright) it is a normal WebSocket.
//
// Same health rules as the phone page (playdown-remote/src/page.html): ping
// every 15 s, drop a link silent for 40 s, back off 1 -> 10 s, re-check the
// moment the app is visible again.

import { Channel, invoke as realInvoke } from "@real-tauri/core";

export type LinkState = "idle" | "connecting" | "up" | "down" | "refused";
type Ev = Record<string, any>;
type Handler = (ev: Ev) => void;

interface Sock {
  send(text: string): void;
  close(): void;
  /** The address that answered. */
  addr: string;
}

/** What to connect to: a paired computer (the app: Rust holds the token) or an
 *  address + per-run token (a browser, development). */
export type Target = { kind: "computer"; id: string } | { kind: "token"; addr: string; token: string };

/** The computer said this device is no longer paired. */
class Revoked extends Error {}

/** One open Playdown window on the computer: a project. */
export interface Workspace {
  ws: string;
  root: string;
  name: string;
  open: boolean;
  sessions: number;
  blocked: number;
}

/** Open the link; the callbacks fire for each text frame and once on close. */
async function openSocket(target: Target, cb: { text(t: string): void; closed(): void }): Promise<Sock> {
  if (target.kind === "computer") {
    const ch = new Channel<{ t: string; d?: string }>();
    ch.onmessage = (m) => {
      if (m.t === "text") cb.text(m.d as string);
      else if (m.t === "closed") cb.closed();
    };
    let opened: { handle: number; addr: string };
    try {
      opened = await realInvoke("link_open", { id: target.id, onEvent: ch });
    } catch (e) {
      if (String(e) === "revoked") throw new Revoked();
      throw new Error(String(e));
    }
    const { handle, addr } = opened;
    return {
      addr,
      send: (t) => void realInvoke("link_send", { handle, text: t }).catch(cb.closed),
      close: () => void realInvoke("link_close", { handle }).catch(() => {}),
    };
  }
  // A browser (development, tests): a normal WebSocket.
  const url = `ws://${target.addr}/ws?token=${encodeURIComponent(target.token)}`;
  return new Promise((resolve, reject) => {
    const ws = new WebSocket(url);
    let opened = false;
    ws.onopen = () => {
      opened = true;
      resolve({ addr: target.addr, send: (t) => ws.send(t), close: () => ws.close() });
    };
    ws.onmessage = (m) => typeof m.data === "string" && cb.text(m.data);
    ws.onclose = () => (opened ? cb.closed() : reject(new Error("could not connect")));
  });
}

const BACKOFF_MAX = 10_000;

class Link {
  state = $state<LinkState>("idle");
  /** The computer's open Playdown windows (projects), newest list it sent. */
  workspaces = $state<Workspace[]>([]);
  /** True when this device may only look (the computer said so in `hello`). */
  viewOnly = $state(false);
  /** Companion's protocol number from `hello` (0 until it says). */
  proto = $state(0);
  addr = $state("");
  /** Why the last attempt failed, for the connect screen. */
  error = $state("");

  #target: Target | null = null;
  #sock: Sock | null = null;
  #gen = 0; // bumped on every new socket, so a late event from an old one is ignored
  #lastRx = 0;
  #backoff = 1000;
  #timers: { reconnect?: any; ping?: any; pong?: any } = {};
  #handlers = new Map<string, Set<Handler>>();
  #pending = new Map<number, { ok(v: any): void; err(e: Error): void; timer: any }>();
  #rid = 0;
  #wanted = false;

  constructor() {
    if (typeof document !== "undefined") {
      document.addEventListener("visibilitychange", () => document.visibilityState === "visible" && this.#healthCheck());
      addEventListener("online", () => this.#healthCheck());
      addEventListener("pageshow", () => this.#healthCheck());
    }
  }

  get online() {
    return this.state === "up";
  }

  /** A browser / test connection with the per-run token. */
  connect(addr: string, token: string) {
    this.#start({ kind: "token", addr: addr.trim(), token: token.trim() });
  }

  /** A paired computer: Rust opens the link and holds the token. */
  connectComputer(id: string) {
    this.#start({ kind: "computer", id });
  }

  #start(t: Target) {
    this.disconnect();
    this.#target = t;
    this.addr = t.kind === "token" ? t.addr : "";
    this.#wanted = true;
    this.error = "";
    this.#backoff = 1000;
    void this.#open();
  }

  disconnect() {
    this.#wanted = false;
    this.#drop("idle");
  }

  on(ev: string, fn: Handler): () => void {
    let set = this.#handlers.get(ev);
    if (!set) this.#handlers.set(ev, (set = new Set()));
    set.add(fn);
    return () => set!.delete(fn);
  }

  send(obj: Ev): boolean {
    if (!this.#sock || this.state !== "up") return false;
    this.#sock.send(JSON.stringify(obj));
    return true;
  }

  /** Run an allowlisted Playdown command on the computer. */
  rpc<T = any>(cmd: string, args: Ev = {}, timeoutMs = 30_000): Promise<T> {
    return new Promise((ok, err) => {
      const rid = ++this.#rid;
      const timer = setTimeout(() => {
        this.#pending.delete(rid);
        err(new Error(`${cmd}: the computer did not answer`));
      }, timeoutMs);
      this.#pending.set(rid, { ok, err, timer });
      if (!this.send({ op: "rpc", rid, cmd, args })) {
        clearTimeout(timer);
        this.#pending.delete(rid);
        err(new Error("not connected to the computer"));
      }
    });
  }

  // ---- internals ----

  #emit(ev: Ev) {
    const set = this.#handlers.get(ev.ev);
    if (set) for (const fn of [...set]) fn(ev);
  }

  async #open() {
    clearTimeout(this.#timers.reconnect);
    if (!this.#wanted || this.#sock || !this.#target) return;
    const gen = ++this.#gen;
    this.state = "connecting";
    let sock: Sock;
    try {
      sock = await openSocket(this.#target, {
        text: (t) => gen === this.#gen && this.#onText(t),
        closed: () => gen === this.#gen && this.#onClosed(),
      });
    } catch (e) {
      if (gen !== this.#gen) return;
      if (e instanceof Revoked) {
        // Never retry: the computer removed this device. The app says so.
        this.#wanted = false;
        this.error = "revoked";
        this.state = "refused";
        return;
      }
      this.error = String((e as Error)?.message ?? e);
      this.state = "down";
      return this.#scheduleReconnect();
    }
    if (gen !== this.#gen) return sock.close();
    this.#sock = sock;
    this.addr = sock.addr;
    this.state = "up";
    this.#backoff = 1000;
    this.#lastRx = Date.now();
    this.#startHeartbeat();
    sock.send(JSON.stringify({ op: "sessions" }));
    this.#emit({ ev: "open" });
  }

  #onText(t: string) {
    this.#lastRx = Date.now();
    let ev: Ev;
    try {
      ev = JSON.parse(t);
    } catch {
      return;
    }
    if (ev.ev === "pong") return;
    if (ev.ev === "hello") {
      this.proto = ev.proto | 0;
      this.viewOnly = ev.view_only === true;
    }
    if (ev.ev === "workspaces" && Array.isArray(ev.workspaces)) this.workspaces = ev.workspaces;
    if (ev.ev === "rpc_result") {
      const p = this.#pending.get(ev.rid);
      if (p) {
        clearTimeout(p.timer);
        this.#pending.delete(ev.rid);
        ev.ok ? p.ok(ev.result) : p.err(new Error(String(ev.error ?? "failed")));
      }
      return;
    }
    this.#emit(ev);
  }

  #onClosed() {
    this.#stopHeartbeat();
    this.#sock = null;
    this.#failPending("connection lost");
    if (!this.#wanted) return;
    this.state = "down";
    this.#emit({ ev: "close" });
    this.#scheduleReconnect();
  }

  #failPending(why: string) {
    for (const [, p] of this.#pending) {
      clearTimeout(p.timer);
      p.err(new Error(why));
    }
    this.#pending.clear();
  }

  #scheduleReconnect() {
    clearTimeout(this.#timers.reconnect);
    const d = this.#backoff;
    this.#backoff = Math.min(this.#backoff * 2, BACKOFF_MAX);
    this.#timers.reconnect = setTimeout(() => void this.#open(), d + Math.floor(Math.random() * 250));
  }

  #startHeartbeat() {
    this.#stopHeartbeat();
    this.#timers.ping = setInterval(() => {
      if (this.state !== "up") return;
      if (Date.now() - this.#lastRx > 40_000) return this.#dropAndReconnect();
      this.#sock?.send('{"op":"ping"}');
    }, 15_000);
  }

  #stopHeartbeat() {
    clearInterval(this.#timers.ping);
    clearTimeout(this.#timers.pong);
  }

  /** Abandon the socket now (a dead link can take minutes to report itself). */
  #drop(next: LinkState) {
    this.#gen++;
    const old = this.#sock;
    this.#sock = null;
    this.#stopHeartbeat();
    clearTimeout(this.#timers.reconnect);
    this.#failPending("connection closed");
    this.state = next;
    try {
      old?.close();
    } catch {
      /* already gone */
    }
  }

  #dropAndReconnect() {
    this.#drop("down");
    this.#backoff = 1000;
    this.#emit({ ev: "close" });
    void this.#open();
  }

  #healthCheck() {
    if (!this.#wanted) return;
    if (this.state === "down") {
      clearTimeout(this.#timers.reconnect);
      this.#backoff = 1000;
      return void this.#open();
    }
    if (this.state !== "up") return;
    const t0 = Date.now();
    this.#sock?.send('{"op":"ping"}');
    clearTimeout(this.#timers.pong);
    this.#timers.pong = setTimeout(() => this.#lastRx < t0 && this.#dropAndReconnect(), 3000);
  }
}

export const link = new Link();
