// Helpers for the phone chat: a port of the Claude chat view of
// playdown-remote's phone page (playdown-remote/src/page.html, "Claude chat
// view"). Everything a session sends is text a model wrote: it is only ever
// rendered as text. The only markup put in as HTML is the static icons below.

export type Json = Record<string, any>;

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
  /** Agents and commands running in the background: id of their card, kind, name, type, step, ms so far. */
  bg?: { id: string; k: "agent" | "cmd"; nm: string; ty?: string; ln?: string; el?: number }[];
}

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

export interface Turn {
  k: string;
  d?: boolean;
  u?: string | null;
  i?: number;
  ims?: string[];
  fl?: string[];
  c?: string;
  div?: string | null;
  ms?: number;
  /** When you sent it / when Claude finished (ms since 1970), and the session's cost then. */
  ts?: number;
  te?: number;
  cost?: number;
  rows?: Json[];
}

/** A file waiting in the composer. */
export interface Attach {
  name: string;
  mime: string;
  data: string;
  url: string;
  size: number;
}

/** Text typed in each chat, kept while you look elsewhere (page.html `drafts`). */
export const drafts: Record<string, string> = {};

// ---- attachments: images are shrunk here, other files go as they are ----
export const MAX_FILE = 5 * 1024 * 1024;
export const MAX_ATTACH = 6;
export const MAX_TOTAL = 12 * 1024 * 1024;
export const MAX_SIDE = 1600;

export function fileSize(n: number): string {
  return n >= 1048576 ? (n / 1048576).toFixed(1) + " MB" : Math.max(1, Math.round(n / 1024)) + " KB";
}

// Pictures come from Playdown as image data URLs. Anything else is not shown:
// a web address would make the phone fetch it.
export const PIC_TYPE = /^image\/(jpeg|png|gif|webp)$/;
export function safePic(u: unknown): string {
  return typeof u === "string" && /^data:image\/(jpeg|png|gif|webp);base64,/.test(u) ? u : "";
}

// ---- workflows ----
export function shortDur(ms: number): string {
  const s = Math.round(ms / 1000);
  if (s < 60) return s + "s";
  const m = Math.floor(s / 60);
  return m < 60 ? m + "m" : Math.floor(m / 60) + "h " + (m % 60) + "m";
}
export function fmtTok(n: number): string {
  return n >= 1e6 ? (n / 1e6).toFixed(1) + "M" : n >= 1000 ? Math.round(n / 1000) + "k" : String(n);
}
/** page.html `timed()`: a duration that ticks while it runs (t0 = its start on this clock). */
export function timedText(pre: string, t0: number, ms: number | undefined, now: number): string {
  return pre + (t0 ? (pre ? " · " : "") + shortDur(Math.max(0, now - t0)) : (ms ?? 0) >= 1000 ? (pre ? " · " : "") + shortDur(ms as number) : "");
}
/** page.html `wfRing()`: the class of the ring in front of a workflow, phase or agent. */
export function ringClass(st: string | undefined): string {
  return st === "run" ? "spin" : "dot " + (st === "err" ? "blocked" : st === "ok" ? "done" : "");
}

// ---- icons (static markup, ours, never from the session) ----
export const CI: Record<string, string> = {
  plus: '<path d="M12 5v14M5 12h14"/>',
  cam: '<path d="M4 8h3l1.5-2h7L17 8h3v11H4z"/><circle cx="12" cy="13" r="3.5"/>',
  photo: '<rect x="3.5" y="4.5" width="17" height="15" rx="2"/><circle cx="9" cy="10" r="1.6"/><path d="M4 18l5-5 4 4 3-3 4 4"/>',
  file: '<path d="M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8z"/><path d="M14 3v5h5M12 17v-6M9.5 13.5L12 11l2.5 2.5"/>',
  doc: '<path d="M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8z"/><path d="M14 3v5h5"/>',
  mic: '<rect x="9" y="3" width="6" height="11" rx="3"/><path d="M5 11a7 7 0 0 0 14 0M12 18v3"/>',
  up: '<path d="M12 19V6M6 11l6-6 6 6"/>',
  stop: '<rect x="7" y="7" width="10" height="10" rx="1.5" fill="currentColor"/>',
  term: '<rect x="3" y="5" width="18" height="14" rx="2"/><path d="M7 10l3 2.5L7 15M12 15h5"/>',
  shield: '<path d="M12 3l7 3v5c0 4.5-3 8-7 10-4-2-7-5.5-7-10V6z"/><path d="M9 12l2 2 4-4"/>',
  edit: '<path d="M4 20h4L19 9l-4-4L4 16z"/><path d="M13.5 6.5l4 4"/>',
  plan: '<path d="M9 6h11M9 12h11M9 18h11"/><path d="M4 6l1 1 1.6-1.8M4 12l1 1 1.6-1.8M4 18l1 1 1.6-1.8"/>',
  bolt: '<path d="M13 3L5 13h6l-1 8 8-10h-6z"/>',
  warn: '<path d="M12 4L2.5 20h19z"/><path d="M12 10v4.5M12 17.2v.1"/>',
  copy: '<rect x="8.5" y="8.5" width="11" height="11" rx="2"/><path d="M15.5 8.5V6A2 2 0 0 0 13.5 4H6A2 2 0 0 0 4 6v7.5A2 2 0 0 0 6 15.5h2.5"/>',
  check: '<path d="M5 12.5 10 17.5 19 7"/>',
  down: '<path d="M12 5v14M6 13l6 6 6-6"/>',
};
export const MODE_ICON: Record<string, string> = { default: "shield", acceptEdits: "edit", plan: "plan", auto: "bolt", bypassPermissions: "warn" };
/** The whole `<svg>` of an icon, for `{@html}` (page.html `svg()`). */
export function svg(name: string): string {
  return '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">' + CI[name] + "</svg>";
}
export const CHEV =
  '<svg viewBox="0 0 12 12"><path d="M4 2.5 7.5 6 4 9.5" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/></svg>';

export function modeInfo(meta: Meta | null, v: string | undefined): [string | undefined, string | undefined, string, boolean] {
  const ms = (meta && meta.modes) || [];
  return ms.find((m) => m[0] === v) || [v, v, "", false];
}

// ---- Paths in chat text (the rendering itself is lib/markdown/render.ts, as on the desktop) ----

/** A path in a code span; `line` when it ends in `:12` or `#L12`. */
export interface PathRef {
  raw: string;
  line?: number;
}

/** A path in a code span: absolute, `~`, `./`, with a folder part, or a bare file name
 *  with an extension (the same rule as the desktop chat). Whether it exists is found out on tap. */
export function pathOf(text: string): PathRef | null {
  let t = text.trim().replace(/^[("'`<[]+/, "").replace(/[.,;:!?)\]}>'"`]+$/, "");
  if (/^https?:\/\//i.test(t)) return null;
  if (/^file:\/\//i.test(t)) {
    try {
      t = decodeURIComponent(t.replace(/^file:\/\//i, ""));
    } catch {
      return null;
    }
  }
  // "src/a.ts:12:3" and "a.md#L5" point at a place inside the file.
  const at = /(?::(\d+)(?::\d+)?|#L(\d+)(?:-L?\d+)?)$/.exec(t);
  if (at) t = t.slice(0, at.index);
  if (!t || t.length > 1000 || /[\n*?|<>"]/.test(t) || t.startsWith("//")) return null;
  const line = Number(at?.[1] ?? at?.[2]) || undefined;
  if (/^(~|[A-Za-z]:)?[\\/]/.test(t) || t === "~" || /^[A-Za-z]:[\\/]/.test(t)) return { raw: t, line };
  if (/[\\/]/.test(t)) return /^[\w.@~$-]/.test(t) && !/\s/.test(t) ? { raw: t, line } : null;
  return /^[\w.@-]+\.[A-Za-z0-9]{1,8}$/.test(t) ? { raw: t, line } : null;
}

/** Where a path in the chat points, on the computer: made absolute against the session's
 *  folder. `~` cannot be told from here. */
export function absPath(raw: string, cwd: string): string | null {
  if (raw === "~" || raw.startsWith("~/") || raw.startsWith("~\\")) return null;
  const win = /^[A-Za-z]:[\\/]/.test(raw) || (!!cwd && /^[A-Za-z]:[\\/]/.test(cwd));
  const sep = win ? "\\" : "/";
  const abs = /^([\\/]|[A-Za-z]:[\\/])/.test(raw);
  if (!abs && !cwd) return null;
  const parts = (abs ? raw : cwd + sep + raw).split(/[\\/]/);
  const out: string[] = [];
  for (const x of parts.slice(1)) {
    if (x === "..") out.pop();
    else if (x && x !== ".") out.push(x);
  }
  return parts[0] + sep + out.join(sep);
}

/** One diff line (`[sign, text]`) as page.html `diffBlock()` shows it. */
export function diffLine(l: [string, string]): { cls: string; text: string } {
  const sign = l[0];
  return {
    cls: sign === "+" ? "a" : sign === "-" ? "d" : sign === "@" ? "h" : "c",
    text: (sign === "@" ? "" : sign === " " ? "  " : sign + " ") + l[1],
  };
}
