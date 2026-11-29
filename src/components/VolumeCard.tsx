import { Archive, HardDrive, Plus, Usb } from "lucide-react";
import type { Volume } from "../lib/types";
import UsageBar from "./UsageBar";

interface Props {
  volume: Volume;
  usedAs: "SOURCE" | "TARGET" | null;
  onAddSource: () => void;
  onSetTarget: () => void;
}

/** Drive tile in the style of a disk analyzer's start screen. */
export default function VolumeCard({ volume, usedAs, onAddSource, onSetTarget }: Props) {
  const Icon = volume.isRemovable ? Usb : HardDrive;
  const title = volume.name || (volume.isRemovable ? "Wechseldatenträger" : "Lokaler Datenträger");
  return (
    <div className="flex flex-col rounded-2xl border border-line bg-panel p-5 transition-colors hover:border-line-hi">
      <div className="flex items-start gap-3">
        <div className="flex h-12 w-12 shrink-0 items-center justify-center rounded-xl bg-gradient-to-br from-line-hi to-line text-muted">
          <Icon size={24} strokeWidth={1.6} />
        </div>
        <div className="min-w-0 flex-1">
          <div className="truncate font-semibold text-white" title={title}>
            {title}
          </div>
          <div className="flex items-center gap-1.5 font-mono text-xs text-muted">
            <span className="truncate">{volume.mountPoint}</span>
            <span className="text-dim">·</span>
            <span>{volume.fileSystem.toUpperCase()}</span>
            {volume.kind !== "UNKNOWN" && (
              <>
                <span className="text-dim">·</span>
                <span>{volume.kind}</span>
              </>
            )}
          </div>
        </div>
      </div>

      <div className="mt-4">
        <UsageBar totalBytes={volume.totalBytes} availableBytes={volume.availableBytes} />
      </div>

      <div className="mt-4 flex gap-2">
        {usedAs ? (
          <span
            className={`w-full rounded-lg border py-1.5 text-center text-xs ${
              usedAs === "TARGET" ? "border-cyan/30 text-cyan" : "border-forge/30 text-forge"
            }`}
          >
            {usedAs === "TARGET" ? "Ist Ziel-Tresor" : "Ist Quelle"}
          </span>
        ) : (
          <>
            <button
              type="button"
              onClick={onAddSource}
              className="flex flex-1 items-center justify-center gap-1.5 rounded-lg border border-forge/40 py-1.5 text-xs font-semibold text-forge transition-colors hover:bg-forge/10"
            >
              <Plus size={13} /> Als Quelle
            </button>
            <button
              type="button"
              onClick={onSetTarget}
              className="flex flex-1 items-center justify-center gap-1.5 rounded-lg border border-cyan/40 py-1.5 text-xs font-semibold text-cyan transition-colors hover:bg-cyan/10"
            >
              <Archive size={13} /> Als Ziel
            </button>
          </>
        )}
      </div>
    </div>
  );
}
