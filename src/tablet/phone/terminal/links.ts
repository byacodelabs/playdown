// Links in the terminal output, ported 1:1 from playdown-remote's phone page
// (page.html: bufferLines / findLinks / linkRows). The terminal is drawn on a
// canvas, so nothing in it can be tapped or selected: list the URLs in recent
// output as real links instead.
import type { Terminal } from "@xterm/xterm";

export function bufferLines(term: Terminal, n: number): string[] {
  const buf = term.buffer.active,
    out: string[] = [];
  for (let i = Math.max(0, buf.length - n); i < buf.length; i++) {
    const row = buf.getLine(i);
    if (!row) continue;
    const s = row.translateToString(true);
    // Rows the terminal soft-wrapped make one line.
    if (row.isWrapped && out.length) out[out.length - 1] += s;
    else out.push(s);
  }
  return out;
}

const URL_RE = /https?:\/\/[^\s"'<>`─-╿]+/g;
const WORD_RE = /^\s*([^\s"'<>`─-╿]+)(.*)$/;

export function findLinks(term: Terminal): string[] {
  const lines = bufferLines(term, 1500),
    found: string[] = [];
  // A line is "full" when it reaches the right edge of the text around it
  // (borders and rules aside) - the only place a TUI breaks a long word -
  // and that edge is near the terminal's width, not a column of short lines.
  const BOX = /[─-╿]/;
  const full = (i: number) => {
    if (lines[i].length < term.cols - 10) return false;
    let max = 0;
    for (let k = Math.max(0, i - 6); k <= Math.min(lines.length - 1, i + 6); k++) {
      if (!BOX.test(lines[k])) max = Math.max(max, lines[k].length);
    }
    return lines[i].length >= max - 1;
  };
  lines.forEach((line, i) => {
    URL_RE.lastIndex = 0;
    let m: RegExpExecArray | null;
    while ((m = URL_RE.exec(line))) {
      let url = m[0],
        j = i,
        atEdge = m.index + url.length === line.length;
      // TUIs such as Claude Code break a long URL onto the next row
      // themselves: when it runs to the edge of a full line, the next
      // line's first word is the rest of it.
      while (atEdge && j + 1 < lines.length && full(j)) {
        const w = WORD_RE.exec(lines[j + 1]);
        if (!w) break;
        url += w[1];
        atEdge = !w[2];
        j++;
      }
      url = url.replace(/[.,;:!?*_'"]+$/, "");
      // Drop a closing bracket the URL didn't open: "(see https://x.io)".
      const opens = (url.match(/[([]/g) || []).length;
      if (/[)\]]$/.test(url) && (url.match(/[)\]]/g) || []).length > opens) url = url.slice(0, -1);
      found.push(url);
    }
  });
  const seen: Record<string, boolean> = {};
  return found
    .reverse()
    .filter((u) => !seen[u] && (seen[u] = true))
    .slice(0, 12);
}

export interface LinkRow {
  href: string;
  note?: string;
}

/** The host part of "host:port" / "[v6]:port" (the address the app reached
 *  the computer on), standing in for the web page's location.hostname. */
export function hostOf(addr: string): string {
  const a = addr.trim();
  if (!a) return "";
  if (a[0] === "[") return a.slice(1, a.indexOf("]") > 0 ? a.indexOf("]") : undefined);
  const i = a.lastIndexOf(":");
  return i > 0 && a.indexOf(":") === i ? a.slice(0, i) : a;
}

// "localhost" in a link means the computer, not this phone: point it at the
// address the app reached the computer on. A phone that came in over the LAN
// also gets the Tailscale address, where servers bound to localhost +
// Tailscale only (like lavish) answer.
const LOOPBACK = /^(https?:\/\/)(localhost|127\.0\.0\.1|0\.0\.0\.0|\[::1\])(?=[:/?#]|$)/i;

export function linkRows(url: string, here: string, tsHost: string): LinkRow[] {
  const rows: LinkRow[] = [];
  const add = (href: string, note?: string) => rows.push({ href, note });
  if (!LOOPBACK.test(url) || !here) {
    add(url);
    return rows;
  }
  const at = (h: string) => url.replace(LOOPBACK, "$1" + (h.indexOf(":") >= 0 ? `[${h}]` : h));
  const was = url.replace(/^https?:\/\//, "").split("/")[0];
  add(at(here), `Was ${was} on the computer. Opens only if that server accepts outside connections.`);
  if (tsHost && tsHost !== here && !/\.ts\.net$/i.test(here)) {
    add(at(tsHost), "Same link over Tailscale, if the one above doesn't load. Needs Tailscale on this phone.");
  }
  return rows;
}
