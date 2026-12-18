/** Formatting for the Meters panel. Unknown values are never shown as 0. */

export const NA = "n/a";

/** 0.234 -> "23%". */
export function pct(share: number | null | undefined): string {
  if (share == null || !Number.isFinite(share)) return NA;
  return `${Math.round(Math.min(1, Math.max(0, share)) * 100)}%`;
}

/** Bytes as GiB with one decimal, the unit Activity Monitor uses. */
export function gib(bytes: number | null | undefined): string {
  if (bytes == null || !Number.isFinite(bytes)) return NA;
  return (bytes / 2 ** 30).toFixed(1);
}

/** A process's memory: "640 MB", "1.4 GB" (binary units, as Activity Monitor). */
export function bytes(n: number | null | undefined): string {
  if (n == null || !Number.isFinite(n)) return NA;
  if (n < 2 ** 30) return `${Math.max(0, Math.round(n / 2 ** 20))} MB`;
  return `${(n / 2 ** 30).toFixed(1)} GB`;
}

/** A process's CPU as a share of one core, so it can pass 100%:
 *  0.004 -> "0.4%", 0.23 -> "23%", 1.5 -> "150%". */
export function cpuShare(share: number | null | undefined): string {
  if (share == null || !Number.isFinite(share)) return NA;
  const p = Math.max(0, share) * 100;
  return p < 10 ? `${p.toFixed(1)}%` : `${Math.round(p)}%`;
}

/** 950 -> "950", 12_345 -> "12k", 1_234 -> "1.2k", 3_400_000 -> "3.4M". */
export function tokens(n: number | null | undefined): string {
  if (n == null || !Number.isFinite(n)) return NA;
  if (n < 1000) return String(Math.round(n));
  if (n < 10_000) return `${(n / 1000).toFixed(1)}k`;
  if (n < 1_000_000) return `${Math.round(n / 1000)}k`;
  return `${(n / 1_000_000).toFixed(1)}M`;
}

/** Seconds-ago in the largest whole unit: "now", "42s", "5m", "3h", "2d". */
export function age(epochSecs: number | null | undefined, nowMs = Date.now()): string {
  if (epochSecs == null || !Number.isFinite(epochSecs)) return NA;
  const s = Math.max(0, Math.round(nowMs / 1000 - epochSecs));
  if (s < 5) return "now";
  if (s < 60) return `${s}s`;
  if (s < 3600) return `${Math.floor(s / 60)}m`;
  if (s < 86400) return `${Math.floor(s / 3600)}h`;
  return `${Math.floor(s / 86400)}d`;
}

/** Reset time: "14:05" today, else "Mon 14:05". */
export function resetAt(epochSecs: number | null | undefined, now = new Date()): string {
  if (epochSecs == null || !Number.isFinite(epochSecs)) return NA;
  const d = new Date(epochSecs * 1000);
  const hm = d.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", hour12: false });
  if (d.toDateString() === now.toDateString()) return hm;
  return `${d.toLocaleDateString([], { weekday: "short" })} ${hm}`;
}

/** Time until a moment: "45m", "2h 14m", "3d 4h". */
export function until(epochSecs: number | null | undefined, nowMs = Date.now()): string {
  if (epochSecs == null || !Number.isFinite(epochSecs)) return NA;
  const m = Math.max(0, Math.round((epochSecs * 1000 - nowMs) / 60_000));
  if (m < 60) return `${m}m`;
  if (m < 1440) return `${Math.floor(m / 60)}h ${m % 60}m`;
  return `${Math.floor(m / 1440)}d ${Math.floor((m % 1440) / 60)}h`;
}

/** Share of a rolling window already gone (for a pace marker), or null. */
export function elapsed(
  resetsAt: number | null | undefined,
  windowMinutes: number | null | undefined,
  nowMs = Date.now(),
): number | null {
  if (resetsAt == null || !windowMinutes) return null;
  const left = (resetsAt * 1000 - nowMs) / 60_000;
  return Math.min(1, Math.max(0, 1 - left / windowMinutes));
}

/** Health of a share against warn / critical lines. */
export function health(share: number | null | undefined, warn = 0.7, critical = 0.9): "ok" | "warn" | "critical" {
  if (share == null || !Number.isFinite(share)) return "ok";
  return share >= critical ? "critical" : share >= warn ? "warn" : "ok";
}
