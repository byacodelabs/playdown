// Claude chat sessions of the computer, as the companion describes them (flat
// `ui` events, BRIDGE_PROTOCOL.md). One Chat per session we watch: the page
// renders it, and every action goes back as a plain request. Nothing here is
// parsed from Claude's own stream format, and all text is shown as text.

import { link } from "../../remote/link.svelte";

export interface Meta {
  st?: string;
  busy?: boolean;
  starting?: boolean;
  mode?: string;
  model?: string;
  modelName?: string;
  effort?: string | null;
  ultra?: boolean;
  tok?: number;
  cost?: number;
  cwd?: string;
  err?: string;
  models?: { v: string; t: string; s?: string; e?: boolean }[];
  levels?: [string, string][];
  modes?: [string, string, string, boolean][];
  ultraOk?: boolean;
  wfs?: { id: string; nm: string; ag: [string, string][] }[];
}

export type Json = Record<string, any>;

export interface Pending {
  r: string;
  n: string;
  v?: string;
  d?: string;
  cmd?: string;
  diff?: [string, string][];
  always?: string;
  q?: { q: string; h: string; m: boolean; o: { l: string; d: string }[] }[];
  plan?: string;
}

export interface HistoryItem {
  id: string;
  t: string;
  p: string;
  m: number;
  sz: number;
  rid: string | null;
}

export class Chat {
  meta = $state<Meta>({});
  pending = $state<Pending[]>([]);
  turns = $state<Json[]>([]);
  offset = $state(0);
  /** Full-size pictures asked for by `${turn key}:${n}`. */
  pics = $state<Record<string, string>>({});
  /** Every step of a workflow agent asked for by `${tool}:${agent}`. */
  steps = $state<Record<string, { count: number; steps: string[] }>>({});
  loaded = $state(false);
  constructor(readonly id: string) {}

  /** A `ui` event: replace our turns from `from` on. A gap means we missed one. */
  apply(ev: Json) {
    const from = Number(ev.from) | 0;
    if (from > this.turns.length) {
      // Out of step (a missed update): ask for the whole chat again.
      link.send({ op: "ui_attach", id: this.id });
      return;
    }
    this.meta = ev.meta ?? {};
    this.pending = ev.pending ?? [];
    this.offset = Number(ev.offset) | 0;
    this.turns = this.turns.slice(0, from).concat(ev.turns ?? []);
    this.loaded = true;
  }
}

class ChatStore {
  chats = $state<Record<string, Chat>>({});
  history = $state<{ cwd: string; sessions: HistoryItem[] } | null>(null);
  #attached = new Set<string>();

  constructor() {
    link.on("ui", (ev) => this.chats[ev.id]?.apply(ev));
    link.on("ui_pic", (ev) => {
      const c = this.chats[ev.id];
      if (c && typeof ev.data === "string" && /^image\/(jpeg|png|gif|webp)$/.test(ev.mime)) {
        c.pics[`${ev.k}:${ev.n}`] = `data:${ev.mime};base64,${ev.data}`;
      }
    });
    link.on("ui_steps", (ev) => {
      const c = this.chats[ev.id];
      if (c) c.steps[`${ev.tool}:${ev.agent}`] = { count: ev.count | 0, steps: Array.isArray(ev.steps) ? ev.steps.map(String) : [] };
    });
    link.on("ui_history", (ev) => {
      this.history = { cwd: String(ev.cwd ?? ""), sessions: Array.isArray(ev.sessions) ? ev.sessions : [] };
    });
    // A new link missed everything: watch the same chats again, from the top.
    link.on("open", () => {
      for (const id of this.#attached) {
        if (this.chats[id]) this.chats[id].turns = [];
        link.send({ op: "ui_attach", id });
      }
    });
    // A chat that is gone from the computer is forgotten here.
    link.on("sessions", (ev) => {
      const live = new Set<string>((ev.sessions ?? []).filter((s: Json) => s.kind === "claude-ui").map((s: Json) => s.id));
      for (const id of [...this.#attached]) if (!live.has(id)) this.detach(id);
    });
  }

  /** Start watching a chat (the computer builds updates only while someone does). */
  attach(id: string): Chat {
    const c = (this.chats[id] ??= new Chat(id));
    if (!this.#attached.has(id)) {
      this.#attached.add(id);
      link.send({ op: "ui_attach", id });
    }
    return c;
  }

  detach(id: string) {
    if (this.#attached.delete(id)) link.send({ op: "ui_detach", id });
    delete this.chats[id];
  }

  // ---- actions (the companion drops them for a view-only device) ----
  send(id: string, text: string, files: { name: string; mime: string; data: string }[] = []) {
    link.send({ op: "ui_send", id, text, ...(files.length ? { files } : {}) });
  }
  allow(id: string, req: string, o: { always?: boolean; mode?: string; answers?: Record<string, string> } = {}) {
    link.send({ op: "ui_allow", id, req, ...o });
  }
  deny(id: string, req: string, message?: string) {
    link.send({ op: "ui_deny", id, req, ...(message ? { message } : {}) });
  }
  interrupt(id: string) {
    link.send({ op: "ui_interrupt", id });
  }
  setMode(id: string, mode: string) {
    link.send({ op: "ui_mode", id, mode });
  }
  setModel(id: string, model: string) {
    link.send({ op: "ui_model", id, model });
  }
  setEffort(id: string, level: string, on?: boolean) {
    link.send({ op: "ui_effort", id, level, ...(on === undefined ? {} : { on }) });
  }
  pic(id: string, k: string, n: number) {
    link.send({ op: "ui_pic", id, k, n });
  }
  loadSteps(id: string, tool: string, agent: string) {
    link.send({ op: "ui_steps", id, tool, agent });
  }
  /** A new chat in a project (a Playdown window), or resume a past session. */
  open(ws: string | undefined, o: { resume?: string; title?: string; terminal?: boolean } = {}) {
    link.send({ op: "ui_open", ...(ws ? { ws } : {}), ...o });
  }
  loadHistory(ws: string | undefined) {
    this.history = null;
    link.send({ op: "ui_history", ...(ws ? { ws } : {}) });
  }
}

export const chats = new ChatStore();

/** A picture from the device, shrunk to fit `side` px, as base64 JPEG. */
export async function shrinkImage(file: File, side = 1600): Promise<{ name: string; mime: string; data: string }> {
  const url = URL.createObjectURL(file);
  try {
    const img = await new Promise<HTMLImageElement>((ok, bad) => {
      const i = new Image();
      i.onload = () => ok(i);
      i.onerror = () => bad(new Error("not an image"));
      i.src = url;
    });
    const k = Math.min(1, side / Math.max(img.naturalWidth, img.naturalHeight));
    const cv = document.createElement("canvas");
    cv.width = Math.max(1, Math.round(img.naturalWidth * k));
    cv.height = Math.max(1, Math.round(img.naturalHeight * k));
    const cx = cv.getContext("2d")!;
    cx.fillStyle = "#fff";
    cx.fillRect(0, 0, cv.width, cv.height);
    cx.drawImage(img, 0, 0, cv.width, cv.height);
    const u = cv.toDataURL("image/jpeg", 0.85);
    return { name: file.name.replace(/\.[^.]+$/, "") + ".jpg", mime: "image/jpeg", data: u.slice(u.indexOf(",") + 1) };
  } finally {
    URL.revokeObjectURL(url);
  }
}

/** Any file as base64 (not an image: sent as is). */
export function fileToB64(file: File): Promise<{ name: string; mime: string; data: string }> {
  return new Promise((ok, bad) => {
    const r = new FileReader();
    r.onload = () => {
      const u = String(r.result);
      ok({ name: file.name, mime: file.type || "application/octet-stream", data: u.slice(u.indexOf(",") + 1) });
    };
    r.onerror = () => bad(new Error("could not read the file"));
    r.readAsDataURL(file);
  });
}
