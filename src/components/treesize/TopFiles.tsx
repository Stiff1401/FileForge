import { Ban, File, Loader2 } from "lucide-react";
import { useEffect, useState } from "react";
import { api, errorMessage } from "../../lib/api";
import { isExcluded } from "../../lib/exclusions";
import { formatBytes, formatDate } from "../../lib/format";
import type { LargeFile } from "../../lib/types";

interface Props {
  rootId: number;
  /** Limit to files below this folder. */
  dirId: number;
  exclusions: string[];
  version: number;
  onOpenDir: (dirId: number) => void;
  onContext: (file: LargeFile, x: number, y: number) => void;
}

function parentOf(path: string): string {
  const i = Math.max(path.lastIndexOf("\\"), path.lastIndexOf("/"));
  return i > 0 ? path.slice(0, i) : path;
}

/** The 100 largest files below the focused folder. */
export default function TopFiles({ rootId, dirId, exclusions, version, onOpenDir, onContext }: Props) {
  const [files, setFiles] = useState<LargeFile[] | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let alive = true;
    setFiles(null);
    setError(null);
    api
      .largestFiles({ rootId, dirId, limit: 100 })
      .then((f) => alive && setFiles(f))
      .catch((err) => alive && setError(errorMessage(err)));
    return () => {
      alive = false;
    };
  }, [rootId, dirId, version]);

  const max = files?.[0]?.sizeBytes ?? 1;

  return (
    <div className="flex h-full flex-col overflow-hidden rounded-xl border border-line bg-panel">
      <div className="grid shrink-0 grid-cols-[36px_minmax(200px,1.2fr)_minmax(200px,1.5fr)_110px_100px] border-b border-line px-3 py-2 text-[11px] tracking-wider text-dim uppercase">
        <div>#</div>
        <div>Datei</div>
        <div>Ordner</div>
        <div>Größe</div>
        <div>Geändert</div>
      </div>
      <div className="min-h-0 flex-1 overflow-auto">
        {error && <div className="p-4 text-sm text-bad">{error}</div>}
        {files === null && !error && (
          <div className="flex items-center gap-2 p-4 text-sm text-muted">
            <Loader2 size={14} className="animate-spin" /> Lade …
          </div>
        )}
        {files?.length === 0 && <div className="p-4 text-sm text-muted">Keine Dateien in diesem Ordner.</div>}
        {files?.map((f, i) => {
          const excluded = isExcluded(f.path, exclusions);
          return (
            <div
              key={f.id}
              className="relative grid cursor-pointer grid-cols-[36px_minmax(200px,1.2fr)_minmax(200px,1.5fr)_110px_100px] items-center px-3 py-1.5 text-xs text-muted hover:bg-panel-hi"
              onClick={() => onOpenDir(f.dirId)}
              onContextMenu={(e) => {
                e.preventDefault();
                onContext(f, e.clientX, e.clientY);
              }}
              title="Klick: Ordner im Baum öffnen"
            >
              <div className="absolute inset-y-1 left-0 rounded-sm bg-forge/10" style={{ width: `${(f.sizeBytes / max) * 100}%` }} />
              <div className="relative font-mono text-dim">{i + 1}</div>
              <div className={`relative flex min-w-0 items-center gap-2 ${excluded ? "text-dim line-through" : "text-white"}`}>
                <File size={13} className="shrink-0 text-dim" />
                <span className="truncate">{f.name}</span>
                {excluded && <Ban size={12} className="shrink-0 text-warn" />}
              </div>
              <div className="relative truncate font-mono text-[11px]" title={parentOf(f.path)}>
                {parentOf(f.path)}
              </div>
              <div className="relative font-mono text-white">{formatBytes(f.sizeBytes)}</div>
              <div className="relative font-mono">{formatDate(f.modifiedAt)}</div>
            </div>
          );
        })}
      </div>
    </div>
  );
}
