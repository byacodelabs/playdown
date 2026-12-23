import { invoke } from "@tauri-apps/api/core";
import { openUrl } from "@tauri-apps/plugin-opener";
import { ui, type MenuItem } from "../stores/ui.svelte";
import { IS_MAC } from "../stores/keymap.svelte";
import { copyText } from "../tauri/clipboard";
import { isRemote } from "../tauri/fs";
import { REVEAL_LABEL, reveal } from "../reveal";
import { groups } from "../stores/groups.svelte";
import { isImage } from "../fileKind";
import { inWorkspace, showInExplorer } from "../explorerReveal";

/** What a click in the chat landed on: a web link or a path on this computer, with the
 *  line it points at (from 1) if it names one. */
type PathTarget = { kind: "path"; raw: string; line?: number };
export type LinkTarget = { kind: "url"; url: string } | PathTarget;

const URL_RE = /^https?:\/\/[^\s<>"]+$/i;
const MAX = 1000;

/** ⌘-click (Ctrl-click off macOS, where Ctrl-click is the context menu). */
export const followModifier = (e: MouseEvent) => (IS_MAC ? e.metaKey : e.ctrlKey);

/** A path in text: absolute, `~`, `./`, with a folder part, or a bare file name
 *  with an extension. Whether it exists is checked later, so a loose guess is fine. */
function looksLikePath(t: string, spaces: boolean): boolean {
  if (!t || t.length > MAX || t.includes("\n") || t.startsWith("//")) return false;
  if (!spaces && /\s/.test(t)) return false;
  if (/^(~|[A-Za-z]:)?[\\/]/.test(t) || t === "~" || /^[A-Za-z]:[\\/]/.test(t)) return true;
  if (/[\\/]/.test(t)) return /^[\w.@~$ -]/.test(t) && !/[*?|<>"]/.test(t);
  return !/\s/.test(t) && /^[\w.@-]+\.[A-Za-z0-9]{1,8}$/.test(t);
}

/** Turn a piece of text (a link, a code span, a selection, a word) into a target. */
export function asTarget(text: string, spaces = false, strict = false): LinkTarget | null {
  let t = text.trim().replace(/^[("'`<[]+/, "").replace(/[.,;:!?)\]}>'"`]+$/, "");
  if (URL_RE.test(t)) return { kind: "url", url: t };
  if (/^file:\/\//i.test(t)) {
    try {
      t = decodeURIComponent(t.replace(/^file:\/\//i, "")).replace(/^\/([A-Za-z]:)/, "$1");
    } catch {
      return null;
    }
  }
  // "src/a.ts:12:3" and "a.md#L5" point at a place inside the file.
  const at = /(?::(\d+)(?::\d+)?|#L(\d+)(?:-L?\d+)?)$/.exec(t);
  if (at) t = t.slice(0, at.index);
  if (!looksLikePath(t, spaces)) return null;
  // Loose prose ("and/or", "read/write") must not count as a path: a word needs a clear shape.
  if (strict && !/^(~|\.{0,2}[\\/]|[A-Za-z]:)/.test(t) && !/\.[A-Za-z0-9]{1,8}$/.test(t) && !/[\\/]$/.test(t)) return null;
  return { kind: "path", raw: t, line: Number(at?.[1] ?? at?.[2]) || undefined };
}

const STOP = /[\s"'`<>()[\]{}|,;=]/;

/** The word under the pointer, for text that is not a link or a code span. */
function wordAt(x: number, y: number): string {
  const r = document.caretRangeFromPoint?.(x, y);
  const n = r?.startContainer;
  if (!r || !n || n.nodeType !== Node.TEXT_NODE) return "";
  const s = n.textContent ?? "";
  let a = r.startOffset;
  let b = a;
  while (a > 0 && !STOP.test(s[a - 1])) a--;
  while (b < s.length && !STOP.test(s[b])) b++;
  return s.slice(a, b);
}

/** The selected text, if the pointer is on it. */
function selectionAt(el: HTMLElement): string {
  const sel = window.getSelection();
  return sel && !sel.isCollapsed && sel.containsNode(el, true) ? sel.toString() : "";
}

/** What is under the pointer: the selection if the pointer is on it, else a link,
 *  an inline code span, or the word itself. */
export function targetAt(e: MouseEvent): LinkTarget | null {
  const el = e.target as HTMLElement | null;
  if (!el || !el.closest || el.closest("input, textarea, [contenteditable]")) return null;
  const picked = selectionAt(el);
  if (picked && picked.length <= MAX) {
    const t = asTarget(picked, true);
    if (t) return t;
  }
  const a = el.closest("a[href]");
  if (a) {
    const href = a.getAttribute("href") ?? "";
    if (href.startsWith("#")) return null;
    return asTarget(href, true) ?? asTarget(a.textContent ?? "", true);
  }
  const code = el.closest("code");
  if (code && !code.closest("pre")) return asTarget(code.textContent ?? "", true);
  return asTarget(wordAt(e.clientX, e.clientY), false, true);
}

type PathInfo = { path: string; dir: boolean };

/** Answers for paths already asked about, for a few seconds: a file can be created or
 *  deleted meanwhile. */
const SEEN_MS = 5000;
const seen = new Map<string, { at: number; info: PathInfo | null }>();

async function resolve(raw: string, cwd: string): Promise<PathInfo | null> {
  if (isRemote(cwd)) return null;
  const key = `${cwd}\0${raw}`;
  const hit = seen.get(key);
  if (hit && Date.now() - hit.at < SEEN_MS) return hit.info;
  const info = await invoke<PathInfo | null>("path_info", { path: raw, base: cwd }).catch(() => null);
  if (seen.size > 500) seen.clear();
  seen.set(key, { at: Date.now(), info });
  return info;
}

/** Show which inline code spans are real paths here: styled like a link, with a hint. */
export async function markPaths(root: HTMLElement, cwd: string) {
  const hint = `Click to open it here, ${IS_MAC ? "⌘" : "Ctrl"}-click to show in the file manager`;
  const spans = [...root.querySelectorAll<HTMLElement>("code")].filter((c) => !c.closest("pre") && !c.closest("a"));
  await Promise.all(
    spans.slice(0, 60).map(async (c) => {
      const t = asTarget(c.textContent ?? "", true);
      if (t?.kind !== "path") return;
      if (!(await resolve(t.raw, cwd)) || !c.isConnected) return;
      c.classList.add("cu-pathlink");
      c.title = hint;
    }),
  );
}

/** A path with a folder part is clearly meant as a path, worth saying when it is missing. */
const strong = (raw: string) => /[\\/~]/.test(raw);

function openLink(url: string) {
  openUrl(url).catch((err) => ui.flash(`Couldn't open the link: ${err}`));
}

/** ⌘/Ctrl-click: open the link in the browser, or show the file in the file manager. */
export async function follow(t: LinkTarget, cwd: string) {
  if (t.kind === "url") return openLink(t.url);
  const info = await resolve(t.raw, cwd);
  if (info) reveal(info.path);
  else if (strong(t.raw)) ui.flash(`Not found on this computer: ${t.raw}`, "error", 2500);
}

/** Can Playdown show it (text, or an image)? Reads the file, so only ask for one that was
 *  clicked, not for every path in a message. */
async function canShow(info: PathInfo): Promise<boolean> {
  if (info.dir) return false;
  return isImage(info.path) || (await invoke<boolean>("is_text_file", { path: info.path }).catch(() => false));
}

/** Plain click on a path: show it in the file explorer, and open it in the editor, at its
 *  line, when Playdown can show it. A file it cannot show, or a folder, is only highlighted
 *  in the explorer. */
async function openPath({ raw, line }: PathTarget, cwd: string) {
  const info = await resolve(raw, cwd);
  if (!info) {
    if (strong(raw)) ui.flash(`Not found on this computer: ${raw}`, "error", 2500);
    return;
  }
  const canOpen = await canShow(info);
  if (canOpen) {
    await groups.openFileAt(info.path, line).catch((err) => ui.flash(`Couldn't open ${info.path}: ${err}`));
  }
  const shown = await showInExplorer(info.path, info.dir);
  if (!shown && !canOpen) {
    ui.flash(
      inWorkspace(info.path) ? "Not shown in the file explorer yet: that folder is not loaded" : "Outside the folder open in the file explorer",
      "error",
      2500,
    );
  }
}

/** The link or inline code span under a plain click, when it is a path (a bare word in
 *  prose is left alone: only ⌘-click goes for those). */
function plainPathAt(e: MouseEvent): PathTarget | null {
  const el = e.target as HTMLElement | null;
  if (!el?.closest || el.closest("input, textarea, [contenteditable]")) return null;
  const sel = window.getSelection();
  if (sel && !sel.isCollapsed) return null; // finishing a text selection
  const a = el.closest("a[href]");
  if (a) {
    const href = a.getAttribute("href") ?? "";
    if (href.startsWith("#")) return null;
    const t = asTarget(href, true) ?? asTarget(a.textContent ?? "", true);
    return t?.kind === "path" ? t : null;
  }
  const code = el.closest("code");
  if (code && !code.closest("pre") && code.classList.contains("cu-pathlink")) {
    const t = asTarget(code.textContent ?? "", true);
    return t?.kind === "path" ? t : null;
  }
  return null;
}

/** Menu items for a target (none when a path does not exist). */
async function menuFor(t: LinkTarget, cwd: string): Promise<MenuItem[]> {
  if (t.kind === "url") {
    return [
      { label: "Open in Browser", action: () => openLink(t.url) },
      { label: "Copy Link", action: () => void copyText(t.url) },
    ];
  }
  const info = await resolve(t.raw, cwd);
  if (!info) return [];
  return [
    { label: (await canShow(info)) ? "Open in Playdown" : "Show in File Explorer", action: () => void openPath(t, cwd) },
    { label: REVEAL_LABEL, action: () => reveal(info.path) },
    { label: "Copy Path", action: () => void copyText(info.path) },
  ];
}

export interface ChatLinksOptions {
  /** The session's folder. */
  cwd: () => string;
  /** Items for the message under the pointer, shown below those of a link or path in it. */
  messageItems: (el: HTMLElement) => MenuItem[];
}

/** Click and right-click handling for a chat transcript: attach to its container. */
export function chatLinks(node: HTMLElement, { cwd, messageItems }: ChatLinksOptions) {
  function onClick(e: MouseEvent) {
    const a = (e.target as HTMLElement | null)?.closest?.("a");
    // A link never navigates the app window.
    if (a) e.preventDefault();
    if (followModifier(e)) {
      const t = targetAt(e);
      if (t) {
        e.preventDefault();
        e.stopPropagation(); // not also a click on the card or button underneath
        void follow(t, cwd());
      }
      return;
    }
    const href = a?.getAttribute("href") ?? "";
    if (/^https?:\/\//i.test(href)) return openLink(href);
    const path = plainPathAt(e);
    if (path) {
      e.stopPropagation();
      void openPath(path, cwd());
    }
  }
  // One menu for all of it. Whether a path exists is known only after asking, too late to
  // let the system's own menu through: so there is always at least "Copy".
  async function onContext(e: MouseEvent) {
    const el = e.target as HTMLElement;
    const t = targetAt(e);
    const own = messageItems(el);
    if (!t && !own.length) return; // the system's menu
    e.preventDefault();
    e.stopPropagation();
    const { clientX: x, clientY: y } = e;
    const picked = selectionAt(el);
    const items = [...(t ? await menuFor(t, cwd()) : []), ...own];
    const copy = picked || (items.length || t?.kind !== "path" ? "" : t.raw);
    if (copy) items.unshift({ label: "Copy", action: () => void copyText(copy) });
    ui.showMenu(x, y, items);
  }
  node.addEventListener("click", onClick, true);
  node.addEventListener("contextmenu", onContext);
  return {
    destroy() {
      node.removeEventListener("click", onClick, true);
      node.removeEventListener("contextmenu", onContext);
    },
  };
}
