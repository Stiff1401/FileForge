import type { NodeKind } from "../../lib/types";

/**
 * Ring/treemap colours: every top-level item of the focused folder gets its
 * own hue (spread evenly, starting at Forge orange); deeper levels keep the
 * hue and get lighter. Files are less saturated, grouped items neutral.
 */
export function hueFor(index: number, count: number): number {
  const n = Math.max(count, 6);
  return (20 + (index * 360) / n) % 360;
}

export function segmentColor(hue: number, depth: number, kind: NodeKind, highlighted = false): string {
  if (kind === "OTHER") return highlighted ? "#5a6273" : "#3a404c";
  const sat = kind === "FILE" ? 45 : 82;
  const light = Math.min(38 + depth * 7 + (highlighted ? 10 : 0), 78);
  return `hsl(${hue.toFixed(1)} ${sat}% ${light}%)`;
}
