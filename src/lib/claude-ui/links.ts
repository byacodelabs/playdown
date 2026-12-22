import { invoke } from "@tauri-apps/api/core";
import { openUrl } from "@tauri-apps/plugin-opener";
import { ui, type MenuItem } from "../stores/ui.svelte";
import { IS_MAC } from "../stores/keymap.svelte";
import { copyText } from "../tauri/clipboard";
import { isRemote } from "../tauri/fs";
import { REVEAL_LABEL, reveal } from "../reveal";

/** What a click in the chat landed on: a web link or a path on this computer. */
export type LinkTarget = { kind: "url"; url: string } | { kind: "path"; raw: string };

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
  t = t.replace(/(?::\d+){1,2}$/, "").replace(/#L\d+(?:-L?\d+)?$/, "");
  if (!looksLikePath(t, spaces)) return null;
  // Loose prose ("and/or", "read/write") must not count as a path: a word needs a clear shape.
  if (strict && !/^(~|\.{0,2}[\\/]|[A-Za-z]:)/.test(t) && !/\.[A-Za-z0-9]{1,8}$/.test(t) && !/[\\/]$/.test(t)) return null;
  return { kind: "path", raw: t };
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

/** What is under the pointer: the selection if the pointer is on it, else a link,
 *  an inline code span, or the word itself. */
export function targetAt(e: MouseEvent): LinkTarget | null {
  const el = e.target as HTMLElement | null;
  if (!el || !el.closest || el.closest("input, textarea, [contenteditable]")) return null;
  const sel = window.getSelection();
  const picked = sel && !sel.isCollapsed ? sel.toString() : "";
  if (picked && picked.length <= MAX && el.nodeType === 1 && sel!.containsNode(el, true)) {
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

/** Answers for paths already asked about: a hit stays, a miss is asked again after a few
 *  seconds (the file may be created meanwhile). */
const seen = new Map<string, { at: number; info: PathInfo | null }>();

async function resolve(raw: string, cwd: string): Promise<PathInfo | null> {
  if (isRemote(cwd)) return null;
  const key = `${cwd}\0${raw}`;
  const hit = seen.get(key);
  if (hit && (hit.info || Date.now() - hit.at < 5000)) return hit.info;
  const info = await invoke<PathInfo | null>("path_info", { path: raw, base: cwd }).catch(() => null);
  if (seen.size > 500) seen.clear();
  seen.set(key, { at: Date.now(), info });
  return info;
}

/** Show which inline code spans are real paths here: styled like a link, with a hint. */
export async function markPaths(root: HTMLElement, cwd: string) {
  const hint = `${IS_MAC ? "⌘" : "Ctrl"}-click to show in the file manager`;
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

/** Right-click menu for a target (nothing when a path does not exist). */
export async function menuFor(t: LinkTarget, cwd: string): Promise<MenuItem[]> {
  if (t.kind === "url") {
    return [
      { label: "Open in Browser", action: () => openLink(t.url) },
      { label: "Copy Link", action: () => void copyText(t.url) },
    ];
  }
  const info = await resolve(t.raw, cwd);
  if (!info) {
    if (strong(t.raw)) ui.flash(`Not found on this computer: ${t.raw}`, "error", 2500);
    return [];
  }
  return [
    { label: REVEAL_LABEL, action: () => reveal(info.path) },
    { label: "Copy Path", action: () => void copyText(info.path) },
  ];
}

/** Click and right-click handling for a chat transcript: attach to its container. */
export function chatLinks(node: HTMLElement, getCwd: () => string) {
  function onClick(e: MouseEvent) {
    const a = (e.target as HTMLElement | null)?.closest?.("a");
    // A link never navigates the app window.
    if (a) e.preventDefault();
    if (followModifier(e)) {
      const t = targetAt(e);
      if (t) {
        e.preventDefault();
        e.stopPropagation(); // not also a click on the card or button underneath
        void follow(t, getCwd());
      }
      return;
    }
    const href = a?.getAttribute("href") ?? "";
    if (/^https?:\/\//i.test(href)) openLink(href);
  }
  function onContext(e: MouseEvent) {
    const t = targetAt(e);
    if (!t) return;
    e.preventDefault();
    e.stopPropagation();
    const { clientX: x, clientY: y } = e;
    void menuFor(t, getCwd()).then((items) => {
      if (items.length) ui.showMenu(x, y, items);
    });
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
