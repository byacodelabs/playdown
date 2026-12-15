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

/** Bar fill level: "" below 70%, "warn" up to 90%, "high" above. */
export function level(share: number | null | undefined): "" | "warn" | "high" {
  if (share == null || !Number.isFinite(share)) return "";
  return share >= 0.9 ? "high" : share >= 0.7 ? "warn" : "";
}
