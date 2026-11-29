import { Archive, ChevronDown, ChevronUp, GripVertical, HardDrive, Network, Pencil, RefreshCw, Trash2, X } from "lucide-react";
import { useEffect, useRef, useState, type DragEvent, type KeyboardEvent } from "react";
import { errorMessage } from "../lib/api";
import { formatBytes, formatCount, formatDate } from "../lib/format";
import type { PathInspection, Root, ScannedRoot } from "../lib/types";
import PathStatusBadge from "./PathStatusBadge";
import UsageBar from "./UsageBar";

interface Props {
  root: Root;
  inspection: PathInspection | undefined;
  onRename: (label: string | null) => Promise<void>;
  onRemove: () => Promise<void>;
  /** Source-only: move one step up (-1) or down (+1). */
  onMove?: (delta: -1 | 1) => void;
  canMoveUp?: boolean;
  canMoveDown?: boolean;
  drag?: {
    isDragging: boolean;
    onDragStart: (e: DragEvent) => void;
    onDragOver: (e: DragEvent) => void;
    onDragEnd: () => void;
  };
  removeHint?: string;
  /** Result of the last scan of this root, if any. */
  scanInfo?: ScannedRoot;
  /** Rescans only this root. */
  onScan?: () => void;
  scanDisabled?: boolean;
}

export default function RootCard({
  root,
  inspection,
  onRename,
  onRemove,
  onMove,
  canMoveUp,
  canMoveDown,
  drag,
  removeHint,
  scanInfo,
  onScan,
  scanDisabled,
}: Props) {
  const isTarget = root.role === "TARGET";
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState(root.label ?? "");
  const [confirmRemove, setConfirmRemove] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (editing) inputRef.current?.select();
  }, [editing]);

  useEffect(() => {
    if (!confirmRemove) return;
    const t = window.setTimeout(() => setConfirmRemove(false), 4000);
    return () => window.clearTimeout(t);
  }, [confirmRemove]);

  async function saveLabel() {
    try {
      await onRename(draft.trim() || null);
      setEditing(false);
      setError(null);
    } catch (err) {
      setError(errorMessage(err));
    }
  }

  async function remove() {
    try {
      await onRemove();
    } catch (err) {
      setError(errorMessage(err));
      setConfirmRemove(false);
    }
  }

  function onKey(e: KeyboardEvent) {
    if (e.key === "Enter") void saveLabel();
    if (e.key === "Escape") {
      setDraft(root.label ?? "");
      setEditing(false);
    }
  }

  const KindIcon = isTarget ? Archive : root.kind === "UNC" ? Network : HardDrive;

  return (
    <div
      draggable={!!drag && !editing}
      onDragStart={drag?.onDragStart}
      onDragOver={drag?.onDragOver}
      onDragEnd={drag?.onDragEnd}
      className={`group relative flex items-center gap-4 rounded-2xl border bg-panel p-4 transition-all ${
        isTarget ? "border-cyan/30 cyan-glow" : "border-line hover:border-line-hi"
      } ${drag?.isDragging ? "scale-[0.99] opacity-40" : ""}`}
    >
      {drag && (
        <span className="cursor-grab text-dim active:cursor-grabbing" title="Ziehen, um die Priorität zu ändern">
          <GripVertical size={18} />
        </span>
      )}

      <div
        className={`relative flex h-14 w-14 shrink-0 items-center justify-center rounded-xl ${
          isTarget ? "bg-cyan/10 text-cyan" : "bg-forge/10 text-forge"
        }`}
      >
        <KindIcon size={26} strokeWidth={1.6} />
        {!isTarget && (
          <span className="absolute -top-1.5 -left-1.5 flex h-6 w-6 items-center justify-center rounded-full border-2 border-panel bg-forge font-mono text-[11px] font-bold text-ink">
            {root.priority}
          </span>
        )}
      </div>

      <div className="min-w-0 flex-1">
        <div className="flex items-center gap-2">
          {editing ? (
            <input
              ref={inputRef}
              value={draft}
              onChange={(e) => setDraft(e.target.value)}
              onKeyDown={onKey}
              onBlur={() => void saveLabel()}
              maxLength={80}
              placeholder="Bezeichnung"
              className="w-64 rounded-md border border-line-hi bg-ink px-2 py-0.5 text-[15px] font-semibold text-white focus:outline-none"
            />
          ) : (
            <button
              type="button"
              onClick={() => {
                setDraft(root.label ?? "");
                setEditing(true);
              }}
              className="flex items-center gap-1.5 truncate text-[15px] font-semibold text-white"
              title="Bezeichnung ändern"
            >
              {root.displayName}
              <Pencil size={12} className="text-dim opacity-0 transition-opacity group-hover:opacity-100" />
            </button>
          )}
          <PathStatusBadge inspection={inspection} />
          {root.kind === "UNC" && <span className="rounded bg-line px-1.5 py-px text-[10px] text-muted">SMB</span>}
        </div>
        <div className="mt-0.5 truncate font-mono text-xs text-muted" title={root.path}>
          {root.path}
        </div>
        {inspection?.totalBytes != null && inspection.availableBytes != null && (
          <div className="mt-2.5 max-w-md">
            <UsageBar totalBytes={inspection.totalBytes} availableBytes={inspection.availableBytes} compact />
          </div>
        )}
        <div className="mt-2 text-[11px] text-dim">
          {scanInfo?.lastScanAt ? (
            <>
              Gescannt {formatDate(scanInfo.lastScanAt, true)} ·{" "}
              <span className="font-mono text-muted">
                {formatCount(scanInfo.fileCount)} Dateien · {formatBytes(scanInfo.totalBytes)}
              </span>
              {!!scanInfo.lastScanErrors && <span className="text-warn"> · {formatCount(scanInfo.lastScanErrors)} nicht lesbar</span>}
            </>
          ) : (
            "Noch nicht gescannt"
          )}
        </div>
        {error && <p className="mt-1.5 text-xs text-bad">{error}</p>}
      </div>

      <div className="flex shrink-0 items-center gap-1">
        {onMove && (
          <div className="flex flex-col">
            <button
              type="button"
              disabled={!canMoveUp}
              onClick={() => onMove(-1)}
              className="rounded p-0.5 text-dim hover:text-white disabled:opacity-20"
              title="Priorität erhöhen"
            >
              <ChevronUp size={16} />
            </button>
            <button
              type="button"
              disabled={!canMoveDown}
              onClick={() => onMove(1)}
              className="rounded p-0.5 text-dim hover:text-white disabled:opacity-20"
              title="Priorität senken"
            >
              <ChevronDown size={16} />
            </button>
          </div>
        )}
        {onScan && (
          <button
            type="button"
            disabled={scanDisabled}
            onClick={onScan}
            className="rounded-lg p-2 text-dim transition-colors hover:bg-forge/10 hover:text-forge disabled:opacity-25 disabled:hover:bg-transparent disabled:hover:text-dim"
            title="Nur diesen Pfad scannen"
          >
            <RefreshCw size={16} />
          </button>
        )}
        {confirmRemove ? (
          <div className="flex items-center gap-1">
            <button
              type="button"
              onClick={() => void remove()}
              className="rounded-lg bg-bad/15 px-2.5 py-1.5 text-xs font-semibold text-bad hover:bg-bad/25"
              title={removeHint}
            >
              Wirklich entfernen
            </button>
            <button type="button" onClick={() => setConfirmRemove(false)} className="rounded p-1 text-dim hover:text-white">
              <X size={14} />
            </button>
          </div>
        ) : (
          <button
            type="button"
            onClick={() => setConfirmRemove(true)}
            className="rounded-lg p-2 text-dim transition-colors hover:bg-bad/10 hover:text-bad"
            title="Aus FileForge entfernen (Dateien bleiben unberührt)"
          >
            <Trash2 size={16} />
          </button>
        )}
      </div>
    </div>
  );
}
