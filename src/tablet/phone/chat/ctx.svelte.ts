// The state of one phone chat (page.html's `chat` object), shared with the
// row / workflow / permission pieces through Svelte context.

import { getContext, setContext } from "svelte";
import { SvelteSet } from "svelte/reactivity";
import { link } from "../../../remote/link.svelte";
import type { Json, Meta, Pending, Turn } from "./lib";

export interface StepList {
  count: number;
  steps: string[];
  tc: number | undefined;
}
export interface Asked {
  t: number;
  n: number;
  tc: number;
}

export class ChatCtx {
  id = $state<string | null>(null);
  turns = $state.raw<Turn[]>([]);
  meta = $state.raw<Meta | null>(null);
  pending = $state.raw<Pending[]>([]);
  offset = $state(0);
  seen = $state(false);
  /** Open / closed cards: `key` = opened, `!key` = closed by hand. */
  opened = new SvelteSet<string>();
  /** Every step of a workflow agent, by `${tool}:${agent}`. */
  steps = $state<Record<string, StepList>>({});
  /** When the steps were asked for (and how often), by `${tool}:${agent}`. */
  asked = $state<Record<string, Asked>>({});
  /** Answers picked on a question card: `${req}:${qIndex}` -> labels. */
  picks = $state<Record<string, string[]>>({});
  /** The clock the running durations tick on (page.html's 1 s interval). */
  now = $state(Date.now());
  /** Bumped by every render (page.html `renderTurnsFrom`). */
  rev = $state(0);

  // Not drawn, only consulted (page.html keeps these on `chat` too).
  stick = true;
  wait = false;
  rx = 0;
  starts: Record<string, number> = {};
  listPos: Record<string, { top: number; bottom: boolean }> = {};

  // Set by PhoneChat.
  render: (force: boolean) => void = () => {};
  flash: (msg: string) => void = () => {};
  openPic: (k: string, n: number, thumb: string) => void = () => {};
  redrawPending: () => void = () => {};
  /** A link or a path tapped in the text of a message. */
  openLink: (url: string) => void = () => {};
  openPath: (raw: string, line?: number) => void = () => {};

  get viewOnly() {
    return link.viewOnly;
  }
  get online() {
    return link.online;
  }

  isOpen(k: string, dflt: boolean): boolean {
    return this.opened.has(k) ? true : this.opened.has("!" + k) ? false : dflt;
  }
  flip(k: string, now: boolean) {
    if (now) {
      this.opened.delete(k);
      this.opened.add("!" + k);
    } else {
      this.opened.add(k);
      this.opened.delete("!" + k);
    }
  }

  /** An action on this chat (dropped when view-only or offline). */
  sendUi(obj: Json) {
    if (link.viewOnly || !link.online || !this.id) return;
    obj.id = this.id;
    link.send(obj);
  }

  /** Playdown sends how long something has been running (`el`), not when it
   *  started: the phone's clock may differ. The start on this clock is worked
   *  out when a snapshot arrives; `el` comes in steps of 5 s, so the smallest
   *  estimate (taken just after a step) is the best. */
  startOf(key: string, el: number | undefined): number {
    if (!el) return 0;
    const e = this.rx - el;
    const p = this.starts[key];
    return (this.starts[key] = p == null ? e : Math.min(p, e));
  }
  /** Note the start of every running workflow and agent in these rows. */
  noteStarts(rows: Json[] | undefined) {
    for (const r of rows ?? []) {
      if (!r || r.t !== "tool") continue;
      if (r.n === "Workflow" && r.wf) {
        const w = r.wf;
        this.startOf("w:" + r.id, w.el);
        for (const a of w.ag ?? []) this.startOf("a:" + r.id + ":" + (a.aid || a.l), a.el);
      }
      this.noteStarts(r.kids);
    }
  }
  /** The start noted for `key` (0 = not running). */
  started(key: string, el: number | undefined): number {
    if (!el) return 0;
    return this.starts[key] ?? this.startOf(key, el);
  }

  /** Ask Playdown for every step of an agent. A lost answer is asked for again (at most 3 times). */
  askSteps(tool: string, a: Json, sk: string) {
    if (!link.online || !this.id) return;
    const q = this.asked[sk] || { t: 0, n: 0, tc: 0 };
    if (Date.now() - q.t < 4000 || q.n >= 3) return;
    this.asked[sk] = { t: Date.now(), n: q.n + 1, tc: a.tc };
    link.send({ op: "ui_steps", id: this.id, tool, agent: a.aid });
    setTimeout(() => {
      if (!this.steps[sk] && this.asked[sk]) this.render(false);
    }, 4500);
  }
}

const KEY = Symbol("phone-chat");
export function setChatCtx(c: ChatCtx) {
  setContext(KEY, c);
}
export function chatCtx(): ChatCtx {
  return getContext<ChatCtx>(KEY);
}
