const UNITS = ["B", "KB", "MB", "GB", "TB", "PB"];

/** 1536 → "1,5 KB" (binary units, German decimal comma). */
export function formatBytes(bytes: number, digits = 1): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  const exp = Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), UNITS.length - 1);
  const value = bytes / 1024 ** exp;
  return `${value.toLocaleString("de-DE", { maximumFractionDigits: exp === 0 ? 0 : digits })} ${UNITS[exp]}`;
}

export function formatCount(n: number): string {
  return n.toLocaleString("de-DE");
}

export function percent(part: number, whole: number): number {
  if (whole <= 0) return 0;
  return Math.min(100, Math.max(0, (part / whole) * 100));
}

/** Bar colour by fill level, matching the TreeSize scale (red > orange > cyan > slate). */
export function usageColor(pct: number): string {
  if (pct >= 90) return "var(--color-bad)";
  if (pct >= 70) return "var(--color-forge)";
  if (pct >= 35) return "var(--color-cyan)";
  return "#64748b";
}

/** Unix seconds → "29.11.2026 14:05". */
export function formatDate(unix: number | null | undefined, withTime = false): string {
  if (!unix) return "–";
  const d = new Date(unix * 1000);
  return withTime
    ? d.toLocaleString("de-DE", { dateStyle: "medium", timeStyle: "short" })
    : d.toLocaleDateString("de-DE", { year: "numeric", month: "2-digit", day: "2-digit" });
}

/** 83_000 ms → "1 min 23 s". */
export function formatDuration(ms: number | null | undefined): string {
  if (ms == null || !Number.isFinite(ms)) return "–";
  const s = Math.round(ms / 1000);
  if (s < 60) return `${s} s`;
  const m = Math.floor(s / 60);
  if (m < 60) return `${m} min ${s % 60} s`;
  return `${Math.floor(m / 60)} h ${m % 60} min`;
}

/** TreeSize bar colour by share of the parent folder (red > orange > cyan > slate). */
export function shareColor(pct: number): string {
  if (pct >= 40) return "#ff4d5e";
  if (pct >= 15) return "#ff6b2b";
  if (pct >= 5) return "#00d4ff";
  return "#64748b";
}
