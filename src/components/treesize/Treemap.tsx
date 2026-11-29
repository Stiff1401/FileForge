import { hierarchy, treemap, treemapSquarify, type HierarchyRectangularNode } from "d3-hierarchy";
import { useMemo, useState } from "react";
import { useElementSize } from "../../hooks/useElementSize";
import { formatBytes } from "../../lib/format";
import type { ChartNode } from "../../lib/types";
import { hueFor, segmentColor } from "./colors";

interface Props {
  data: ChartNode;
  onZoom: (dirId: number) => void;
  onContext: (node: ChartNode, x: number, y: number) => void;
}

type TNode = HierarchyRectangularNode<ChartNode> & { hue?: number };

/** Copies the chart tree down to `levels` levels (deeper sizes stay as leaves). */
function prune(node: ChartNode, levels: number): ChartNode {
  if (levels === 0 || node.children.length === 0) return { ...node, children: [] };
  return { ...node, children: node.children.map((c) => prune(c, levels - 1)) };
}

/** Zoomable squarified treemap, two levels deep. */
export default function Treemap({ data, onZoom, onContext }: Props) {
  const [ref, { width, height }] = useElementSize<HTMLDivElement>();
  const [hover, setHover] = useState<ChartNode | null>(null);

  const nodes = useMemo(() => {
    if (width < 10 || height < 10) return [] as TNode[];
    const root = hierarchy(prune(data, 2), (d) => (d.children.length ? d.children : null))
      .sum((d) => (d.children.length ? 0 : Math.max(d.sizeBytes, 0)))
      .sort((a, b) => (b.value ?? 0) - (a.value ?? 0));
    const laid = treemap<ChartNode>()
      .tile(treemapSquarify.ratio(1.3))
      .size([width, height])
      .paddingOuter(3)
      .paddingInner(2)
      .paddingTop((n) => (n.depth === 1 && n.children ? 20 : n.depth === 0 ? 0 : 3))
      .round(true)(root) as TNode;
    const top = (laid.children ?? []) as TNode[];
    top.forEach((c, i) => {
      const hue = hueFor(i, top.length);
      c.each((d) => {
        (d as TNode).hue = hue;
      });
    });
    return laid.descendants().filter((n) => n.depth > 0) as TNode[];
  }, [data, width, height]);

  return (
    <div className="flex h-full flex-col">
      <div ref={ref} className="relative min-h-0 flex-1 overflow-hidden rounded-xl bg-ink">
        {nodes.map((n) => {
          const d = n.data;
          const w = n.x1 - n.x0;
          const h = n.y1 - n.y0;
          if (w < 2 || h < 2) return null;
          const isGroup = n.depth === 1 && !!n.children;
          const clickable = d.kind === "DIR" && d.id !== null;
          return (
            <div
              key={`${n.depth}-${d.kind}-${d.id ?? d.path}`}
              className={`absolute overflow-hidden rounded-[3px] ${clickable ? "cursor-pointer" : ""} ${
                isGroup ? "" : "transition-[filter] hover:brightness-125"
              }`}
              style={{
                left: n.x0,
                top: n.y0,
                width: w,
                height: h,
                background: isGroup ? `hsl(${n.hue ?? 0} 30% 16%)` : segmentColor(n.hue ?? 0, n.depth + 1, d.kind),
              }}
              onMouseEnter={(e) => {
                e.stopPropagation();
                setHover(d);
              }}
              onMouseLeave={() => setHover(null)}
              onClick={(e) => {
                e.stopPropagation();
                if (clickable) onZoom(d.id!);
              }}
              onContextMenu={(e) => {
                e.preventDefault();
                e.stopPropagation();
                if (d.kind !== "OTHER") onContext(d, e.clientX, e.clientY);
              }}
            >
              {(isGroup || (w > 60 && h > 26)) && (
                <div className={`truncate px-1.5 pt-0.5 text-[11px] leading-[18px] ${isGroup ? "font-semibold text-white/90" : "text-ink/85"}`}>
                  {d.name}
                  {w > 120 && <span className="ml-1.5 font-mono opacity-70">{formatBytes(d.sizeBytes)}</span>}
                </div>
              )}
            </div>
          );
        })}
      </div>
      <div className="mt-2 h-5 truncate font-mono text-xs text-muted">
        {hover ? (
          <>
            <span className="text-white">{hover.path}</span> · {formatBytes(hover.sizeBytes)}
            {hover.kind === "DIR" && ` · ${hover.fileCount.toLocaleString("de-DE")} Dateien`}
          </>
        ) : (
          "Ordner anklicken zum Hineinzoomen, Rechtsklick für Aktionen"
        )}
      </div>
    </div>
  );
}
