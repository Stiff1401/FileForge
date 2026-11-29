import { formatBytes, percent, usageColor } from "../lib/format";

interface Props {
  totalBytes: number;
  availableBytes: number;
  compact?: boolean;
}

/** Drive fill bar with "x frei von y" caption. */
export default function UsageBar({ totalBytes, availableBytes, compact }: Props) {
  const used = Math.max(0, totalBytes - availableBytes);
  const pct = percent(used, totalBytes);
  const color = usageColor(pct);
  return (
    <div className="w-full">
      <div className={`overflow-hidden rounded-full bg-line ${compact ? "h-1.5" : "h-2.5"}`}>
        <div
          className="h-full rounded-full transition-[width] duration-500"
          style={{ width: `${pct}%`, background: `linear-gradient(90deg, color-mix(in srgb, ${color} 70%, transparent), ${color})` }}
        />
      </div>
      <div className="mt-1.5 flex justify-between font-mono text-[11px] text-muted">
        <span>
          <span className="text-white">{formatBytes(availableBytes)}</span> frei
        </span>
        <span>
          {pct.toFixed(0)} % von {formatBytes(totalBytes)}
        </span>
      </div>
    </div>
  );
}
