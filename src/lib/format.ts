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
