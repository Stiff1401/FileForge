import { AlertTriangle, CheckCircle2, ChevronDown, Loader2, Pause, Play, ShieldCheck, Square, XCircle } from "lucide-react";
import { useState } from "react";
import type { ScanController } from "../hooks/useScan";
import { api, errorMessage } from "../lib/api";
import { formatBytes, formatCount, formatDuration } from "../lib/format";
import type { RootScanSummary, ScanErrorRow } from "../lib/types";

interface Props {
  scan: ScanController;
  ready: boolean;
  readinessText: string;
}

function Counter({ label, value }: { label: string; value: string }) {
  return (
    <div>
      <div className="text-[11px] tracking-wider text-dim uppercase">{label}</div>
      <div className="font-mono text-lg text-white">{value}</div>
    </div>
  );
}

function SummaryRow({ s }: { s: RootScanSummary }) {
  const [errors, setErrors] = useState<ScanErrorRow[] | null>(null);
  const [open, setOpen] = useState(false);
  const Icon = s.status === "COMPLETED" ? CheckCircle2 : s.status === "CANCELLED" ? Square : XCircle;
  const color = s.status === "COMPLETED" ? "text-ok" : s.status === "CANCELLED" ? "text-warn" : "text-bad";

  async function toggle() {
    setOpen((o) => !o);
    if (errors === null) {
      try {
        setErrors(await api.scanErrors(s.rootId));
      } catch (err) {
        setErrors([{ path: "", message: errorMessage(err) }]);
      }
    }
  }

  return (
    <div className="rounded-lg bg-ink/60 px-3 py-2 text-sm">
      <div className="flex flex-wrap items-center gap-x-4 gap-y-1">
        <span className={`flex items-center gap-1.5 font-semibold ${color}`}>
          <Icon size={14} /> {s.rootName}
        </span>
        {s.status === "COMPLETED" ? (
          <span className="font-mono text-xs text-muted">
            {formatCount(s.files)} Dateien · {formatCount(s.dirs)} Ordner · {formatBytes(s.bytes)} · {formatDuration(s.durationMs)}
          </span>
        ) : (
          <span className="text-xs text-muted">{s.message}</span>
        )}
        {s.status === "COMPLETED" && s.errors > 0 && (
          <button type="button" onClick={() => void toggle()} className="ml-auto flex items-center gap-1 text-xs text-warn hover:underline">
            <AlertTriangle size={12} /> {formatCount(s.errors)} nicht lesbar
            <ChevronDown size={12} className={open ? "rotate-180" : ""} />
          </button>
        )}
      </div>
      {open && (
        <ul className="mt-2 max-h-48 overflow-y-auto rounded-md border border-line bg-ink p-2 font-mono text-[11px] text-muted">
          {errors === null && <li>Lade …</li>}
          {errors?.map((e, i) => (
            <li key={i} className="truncate" title={`${e.path}\n${e.message}`}>
              <span className="text-white/80">{e.path}</span> · {e.message}
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

export default function ScanPanel({ scan, ready, readinessText }: Props) {
  const [error, setError] = useState<string | null>(null);
  const p = scan.progress;

  async function run(action: () => Promise<void>) {
    setError(null);
    try {
      await action();
    } catch (err) {
      setError(errorMessage(err));
    }
  }

  const pct = p?.fraction != null ? Math.round(p.fraction * 100) : null;

  return (
    <div className="rounded-2xl border border-line bg-panel p-5">
      <div className="flex flex-wrap items-center gap-6">
        <div className="flex min-w-0 flex-1 flex-col gap-1.5 text-sm">
          {scan.running && p ? (
            <>
              <div className="flex items-center gap-2 text-white">
                {scan.paused ? <Pause size={16} className="text-warn" /> : <Loader2 size={16} className="animate-spin text-forge" />}
                {scan.paused ? "Pausiert" : p.phase === "SAVING" ? "Speichere Index" : "Scanne"} · {p.rootName}
                <span className="font-mono text-xs text-dim">
                  ({p.rootIndex}/{p.rootCount})
                </span>
              </div>
              <div className="truncate font-mono text-xs text-muted" title={p.currentPath}>
                {p.phase === "SAVING" ? `${formatCount(p.rowsSaved)} von ${formatCount(p.filesScanned + p.dirsScanned)} Einträgen gespeichert` : p.currentPath}
              </div>
            </>
          ) : (
            <>
              <div className="flex items-center gap-2 text-white">
                <ShieldCheck size={16} className={ready ? "text-ok" : "text-dim"} />
                {ready ? "Bereit für den Scan" : "Mindestens eine Quelle festlegen"}
              </div>
              <div className="font-mono text-xs text-muted">{readinessText}</div>
              <div className="text-xs text-dim">Der Scan liest nur Dateiinformationen. Es werden keine Dateien verändert.</div>
            </>
          )}
        </div>

        <div className="flex gap-2">
          {!scan.running ? (
            <button
              type="button"
              disabled={!ready}
              onClick={() => void run(() => scan.start())}
              className="flex items-center gap-2 rounded-xl bg-forge px-5 py-2.5 text-sm font-semibold text-ink forge-glow transition-transform hover:scale-[1.02] disabled:cursor-not-allowed disabled:opacity-35 disabled:shadow-none"
            >
              <Play size={16} /> Alle scannen
            </button>
          ) : (
            <>
              {scan.paused ? (
                <button
                  type="button"
                  onClick={() => void run(scan.resume)}
                  className="flex items-center gap-2 rounded-xl bg-forge px-4 py-2.5 text-sm font-semibold text-ink"
                >
                  <Play size={16} /> Fortsetzen
                </button>
              ) : (
                <button
                  type="button"
                  disabled={p?.phase === "SAVING"}
                  onClick={() => void run(scan.pause)}
                  className="flex items-center gap-2 rounded-xl border border-line-hi px-4 py-2.5 text-sm text-white hover:bg-panel-hi disabled:opacity-35"
                >
                  <Pause size={16} /> Pause
                </button>
              )}
              <button
                type="button"
                onClick={() => void run(scan.cancel)}
                className="flex items-center gap-2 rounded-xl border border-bad/40 px-4 py-2.5 text-sm text-bad hover:bg-bad/10"
              >
                <Square size={14} /> Abbrechen
              </button>
            </>
          )}
        </div>
      </div>

      {scan.running && p && (
        <div className="mt-5">
          <div className="h-2 overflow-hidden rounded-full bg-line">
            {pct !== null ? (
              <div
                className="h-full rounded-full bg-gradient-to-r from-forge/70 to-forge transition-[width] duration-300"
                style={{ width: `${pct}%` }}
              />
            ) : (
              <div className="h-full w-1/3 animate-[ff-indeterminate_1.4s_ease-in-out_infinite] rounded-full bg-forge/80" />
            )}
          </div>
          <div className="mt-4 grid grid-cols-2 gap-4 sm:grid-cols-6">
            <Counter label="Dateien" value={formatCount(p.filesScanned)} />
            <Counter label="Ordner" value={formatCount(p.dirsScanned)} />
            <Counter label="Größe" value={formatBytes(p.bytesScanned)} />
            <Counter label="Nicht lesbar" value={formatCount(p.errors)} />
            <Counter label="Dauer" value={formatDuration(p.elapsedMs)} />
            <Counter label="Restzeit" value={p.etaMs != null ? `≈ ${formatDuration(p.etaMs)}` : pct !== null ? "…" : "–"} />
          </div>
        </div>
      )}

      {!scan.running && scan.finished && (
        <div className="mt-5 flex flex-col gap-2">
          <div className="text-xs tracking-wider text-dim uppercase">
            Letzter Scan {scan.finished.cancelled ? "(abgebrochen)" : ""} · {formatDuration(scan.finished.durationMs)}
          </div>
          {scan.finished.roots.map((s) => (
            <SummaryRow key={s.rootId} s={s} />
          ))}
        </div>
      )}

      {error && <p className="mt-3 text-sm text-bad">{error}</p>}
    </div>
  );
}
