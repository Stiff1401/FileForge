import { hierarchy, partition, type HierarchyRectangularNode } from "d3-hierarchy";
import { arc } from "d3-shape";
import { useMemo } from "react";
import { useElementSize } from "../../hooks/useElementSize";
import { formatBytes, formatCount } from "../../lib/format";
import type { ChartNode } from "../../lib/types";
import { hueFor, segmentColor } from "./colors";

export type SunNode = HierarchyRectangularNode<ChartNode> & { hue?: number };

interface Props {
  data: ChartNode;
  /** Path of the item highlighted from outside (side list hover). */
  highlightPath: string | null;
  /** Hovered item shown in the centre instead of the focused folder. */
  hovered: ChartNode | null;
  onHover: (node: ChartNode | null) => void;
  onZoom: (dirId: number) => void;
  onUp: (() => void) | null;
  onContext: (node: ChartNode, x: number, y: number) => void;
}

const MIN_ANGLE = 0.003;

/** Prepares the partition layout and assigns hues by top-level ancestor. */
export function layoutSunburst(data: ChartNode): SunNode[] {
  const root = hierarchy<ChartNode>(data, (d) => (d.children.length ? d.children : null)).sum((d) =>
    d.children.length ? 0 : Math.max(d.sizeBytes, 0),
  );
  const depth = Math.max(root.height, 1);
  const nodes = partition<ChartNode>()
    .size([2 * Math.PI, depth + 1])(root)
    .descendants() as SunNode[];
  const top = (root.children ?? []) as SunNode[];
  top.forEach((c, i) => {
    const hue = hueFor(i, top.length);
    c.each((d) => {
      (d as SunNode).hue = hue;
    });
  });
  return nodes;
}

/** Disk-analyzer style ring chart of the focused folder. */
export default function Sunburst({ data, highlightPath, hovered, onHover, onZoom, onUp, onContext }: Props) {
  const [ref, { width, height }] = useElementSize<HTMLDivElement>();
  const nodes = useMemo(() => layoutSunburst(data), [data]);

  const size = Math.max(Math.min(width, height), 0);
  const radius = size / 2 - 6;
  const maxDepth = nodes.reduce((m, n) => Math.max(m, n.depth), 1);
  const inner = radius * 0.27;
  const ring = (radius - inner) / maxDepth;

  const arcGen = useMemo(
    () =>
      arc<SunNode>()
        .startAngle((d) => d.x0)
        .endAngle((d) => d.x1)
        .padAngle((d) => Math.min((d.x1 - d.x0) / 2, 0.004))
        .padRadius(radius)
        .innerRadius((d) => inner + (d.y0 - 1) * ring + 1)
        .outerRadius((d) => inner + (d.y1 - 1) * ring - 1)
        .cornerRadius(2),
    [inner, ring, radius],
  );

  const visible = nodes.filter((n) => n.depth > 0 && n.x1 - n.x0 > MIN_ANGLE);

  return (
    <div ref={ref} className="relative h-full w-full">
      {size > 40 && (
        <svg width={width} height={height} className="absolute inset-0">
          <g transform={`translate(${width / 2},${height / 2})`}>
            {visible.map((n) => {
              const d = n.data;
              const hl = highlightPath !== null && (d.path === highlightPath || d.path.startsWith(highlightPath + "\\") || d.path.startsWith(highlightPath + "/"));
              const clickable = d.kind === "DIR" && d.id !== null;
              return (
                <path
                  key={`${d.kind}-${d.id ?? d.path}-${n.depth}`}
                  d={arcGen(n) ?? undefined}
                  fill={segmentColor(n.hue ?? 0, n.depth, d.kind, hl)}
                  stroke="#121212"
                  strokeWidth={0.6}
                  className={`transition-[fill,opacity] duration-150 ${clickable ? "cursor-pointer" : ""}`}
                  opacity={highlightPath !== null && !hl ? 0.55 : 1}
                  onMouseEnter={() => onHover(d)}
                  onMouseLeave={() => onHover(null)}
                  onClick={() => clickable && onZoom(d.id!)}
                  onContextMenu={(e) => {
                    e.preventDefault();
                    if (d.kind !== "OTHER") onContext(d, e.clientX, e.clientY);
                  }}
                />
              );
            })}
            <circle
              r={inner - 3}
              fill="#1a1d24"
              stroke="#252a34"
              className={onUp ? "cursor-pointer" : ""}
              onClick={() => onUp?.()}
              onMouseEnter={() => onHover(null)}
            >
              {onUp && <title>Eine Ebene nach oben</title>}
            </circle>
          </g>
        </svg>
      )}
      <CenterLabel focus={data} shown={hovered ?? data} inner={inner} canGoUp={!!onUp && !hovered} />
    </div>
  );
}

function CenterLabel({ focus, shown, inner, canGoUp }: { focus: ChartNode; shown: ChartNode; inner: number; canGoUp: boolean }) {
  const share = focus.sizeBytes > 0 && shown !== focus ? (shown.sizeBytes / focus.sizeBytes) * 100 : null;
  return (
    <div className="pointer-events-none absolute inset-0 flex items-center justify-center">
      <div className="flex flex-col items-center text-center" style={{ maxWidth: inner * 1.6 }}>
        <div className="w-full truncate text-sm font-semibold text-white">{shown.name}</div>
        <div className="font-mono text-xl text-forge">{formatBytes(shown.sizeBytes)}</div>
        <div className="font-mono text-[10px] text-dim">
          {share !== null ? `${share.toLocaleString("de-DE", { maximumFractionDigits: 1 })} % · ` : ""}
          {shown.kind === "FILE" ? "Datei" : `${formatCount(shown.fileCount)} Dateien`}
        </div>
        {canGoUp && <div className="mt-1 text-[10px] text-dim">Klick: nach oben</div>}
      </div>
    </div>
  );
}
