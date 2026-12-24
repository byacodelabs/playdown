// Quick actions (the floating button and its radial menu), constants ported
// 1:1 from playdown-remote's phone page. Settings live in localStorage under
// the same key the web page uses.

export interface Template {
  text: string;
  run: boolean;
}
export interface QuickPrefs {
  pos: string;
  size: string;
  templates: (Template | null | undefined)[];
}

export const PREFS = "playdown-remote.quick";
export const SIZES: Record<string, number> = { s: 44, m: 54, l: 64 };
export const MAX_TEMPLATES = 4;

export function loadPrefs(): QuickPrefs {
  const prefs: QuickPrefs = { pos: "br", size: "m", templates: [] };
  try {
    Object.assign(prefs, JSON.parse(localStorage.getItem(PREFS) as string) || {});
  } catch {
    /* private mode */
  }
  if (!Array.isArray(prefs.templates)) prefs.templates = [];
  return prefs;
}

export function savePrefs(prefs: QuickPrefs) {
  try {
    localStorage.setItem(PREFS, JSON.stringify(prefs));
  } catch {
    /* private mode */
  }
}

export const ICONS: Record<string, string> = {
  plus: '<path d="M12 5v14M5 12h14"/>',
  mic: '<rect x="9" y="3" width="6" height="11" rx="3"/><path d="M5 11a7 7 0 0 0 14 0M12 18v3"/>',
  keys: '<rect x="2" y="6" width="20" height="12" rx="2"/><path d="M6 10h.01M10 10h.01M14 10h.01M18 10h.01M7 14h10"/>',
  link: '<path d="M10 14a4 4 0 0 0 5.7 0l3-3a4 4 0 0 0-5.7-5.7l-1 1"/><path d="M14 10a4 4 0 0 0-5.7 0l-3 3a4 4 0 0 0 5.7 5.7l1-1"/>',
  sliders:
    '<path d="M4 6h10M18 6h2M4 12h4M12 12h8M4 18h12"/><circle cx="16" cy="6" r="2"/><circle cx="10" cy="12" r="2"/><circle cx="18" cy="18" r="2"/>',
};
export const icon = (name: string) =>
  `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">${ICONS[name]}</svg>`;

// The menu fans out around the button: actions on an inner ring, templates
// on an outer one, over the quarter (corner) or half (edge) of the circle
// that faces the screen. Each arc runs [from, to] in degrees, 0 = right,
// 90 = down.
export const ARCS: Record<string, [number, number]> = { br: [180, 270], bl: [0, -90], mr: [270, 90], ml: [-90, 90] };

/** One choice on the ring, laid out by fan(). */
export interface RingItem {
  k: string;
  label: string;
  run: () => void;
  icon?: string;
  text?: string;
  enter?: boolean;
  x: number;
  y: number;
  reach: number;
  /** Start position, folded into the button (cleared to fan out). */
  fold: string | null;
}

type Item = Omit<RingItem, "x" | "y" | "reach" | "fold">;

/** Lay items along the arc at radius r, kept inside the area. */
export function fan(pos: string, list: Item[], r: number, size: number, cx: number, cy: number, area: { width: number; height: number }): RingItem[] {
  const arc = ARCS[pos] || ARCS.br,
    pad = size / 2 + 6;
  return list.map((it, i) => {
    const a = ((arc[0] + (arc[1] - arc[0]) * (list.length === 1 ? 0.5 : i / (list.length - 1))) * Math.PI) / 180;
    const x = Math.max(pad, Math.min(area.width - pad, cx + r * Math.cos(a)));
    const y = Math.max(pad, Math.min(area.height - pad, cy + r * Math.sin(a)));
    return { ...it, x, y, reach: size / 2 + 10, fold: `translate(${cx - x}px, ${cy - y}px) scale(.3)` };
  });
}
