import { useVirtualizer } from "@tanstack/react-virtual";
import {
  AlertTriangle,
  CheckCircle2,
  ChevronDown,
  Cloud,
  Copy,
  Crown,
  FileDown,
  FolderSearch,
  Layers,
  Loader2,
  Network,
  Pause,
  Play,
  RotateCcw,
  ScanLine,
  Search,
  ShieldCheck,
  Square,
  X,
} from "lucide-react";
import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import type { DedupeController } from "../hooks/useDedupe";
import { api, errorMessage, pickCsvTarget, revealInExplorer } from "../lib/api";
import { formatBytes, formatCount, formatDate, formatDuration, percent } from "../lib/format";
import type { DedupeFinished, DedupeStage, DuplicateAction, DuplicateGroup, DuplicateSummary, GroupFilter } from "../lib/types";

interface Props {
  dedupe: DedupeController;
  /** Increments after each scan (index rows changed). */
  scanVersion: number;
  scanRunning: boolean;
  onGoToScan: () => void;
  onChanged: () => void;
}

const PAGE = 150;
const FILES_COLLAPSED = 6;

const STAGES: { id: DedupeStage; label: string; hint: string }[] = [
  { id: "SIZE", label: "Größe", hint: "Dateien mit gleicher Größe finden" },
  { id: "PARTIAL", label: "Teil-Hash", hint: "blake3 über Anfang und Ende (je 64 KB)" },
  { id: "FULL", label: "SHA-256", hint: "Vollständiger Hash der verbleibenden Kandidaten" },
  { id: "RESOLVE", label: "Auswahl", hint: "Pro Gruppe die zu behaltende Datei bestimmen" },
];

const MIN_SIZES: { label: string; bytes: number }[] = [
  { label: "Alle Dateien", bytes: 1 },
  { label: "ab 100 KB", bytes: 100 * 1024 },
  { label: "ab 1 MB", bytes: 1024 ** 2 },
  { label: "ab 10 MB", bytes: 10 * 1024 ** 2 },
  { label: "ab 100 MB", bytes: 100 * 1024 ** 2 },
];

const ACTIONS: { id: DuplicateAction; label: string; hint: string }[] = [
  { id: "SKIP", label: "Überspringen (Standard)", hint: "Duplikate werden nicht kopiert und in duplicates_report.csv aufgeführt." },
  { id: "QUARANTINE", label: "In 99_Quarantine kopieren", hint: "Duplikate landen gesammelt im Ordner 99_Quarantine des Ziels." },
  { id: "HARDLINK", label: "Als Hardlink anlegen", hint: "Nur NTFS und nur auf demselben Laufwerk; sonst wird übersprungen." },
];

function Kpi({ icon, label, value, sub, accent }: { icon: ReactNode; label: string; value: string; sub?: string; accent?: boolean }) {
  return (
    <div className="rounded-2xl border border-line bg-panel p-4">
      <div className="flex items-center gap-2 text-[11px] tracking-wider text-dim uppercase">
        {icon}
        {label}
      </div>
      <div className={`mt-1 font-mono text-2xl ${accent ? "text-forge" : "text-white"}`}>{value}</div>
      {sub && <div className="mt-0.5 text-xs text-muted">{sub}</div>}
    </div>
  );
}

function Stepper({ stage, running }: { stage: DedupeStage | null; running: boolean }) {
  const current = stage ? STAGES.findIndex((s) => s.id === stage) : -1;
  return (
    <ol className="flex items-center gap-1.5">
      {STAGES.map((s, i) => {
        const done = running && i < current;
        const active = running && i === current;
        return (
          <li key={s.id} className="flex items-center gap-1.5" title={s.hint}>
            <span
              className={`flex h-6 items-center gap-1.5 rounded-full border px-2.5 text-[11px] ${
                active
                  ? "border-forge/60 bg-forge/15 text-forge"
                  : done
                    ? "border-ok/40 bg-ok/10 text-ok"
                    : "border-line-hi text-muted"
              }`}
            >
              <span className="font-mono">{i + 1}</span> {s.label}
            </span>
            {i < STAGES.length - 1 && <span className="h-px w-3 bg-line-hi" />}
          </li>
        );
      })}
    </ol>
  );
}

function LastRun({ run }: { run: DedupeFinished }) {
  const [open, setOpen] = useState(false);
  return (
    <div className="text-xs text-muted">
      <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
        {run.failed ? (
          <span className="flex items-center gap-1 text-bad">
            <AlertTriangle size={12} /> Fehlgeschlagen: {run.failed}
          </span>
        ) : run.cancelled ? (
          <span className="flex items-center gap-1 text-warn">
            <Square size={12} /> Abgebrochen (Teilergebnis)
          </span>
        ) : (
          <span className="flex items-center gap-1 text-ok">
            <CheckCircle2 size={12} /> Letzte Suche {formatDate(run.finishedAt, true)}
          </span>
        )}
        <span className="font-mono">
          {formatCount(run.candidates)} Kandidaten · {formatCount(run.partialHashed)} Teil-Hashes · {formatCount(run.fullHashed)} SHA-256 ·{" "}
          {formatBytes(run.bytesRead)} gelesen · {formatDuration(run.durationMs)}
        </span>
        {(run.cloudSkipped ?? 0) > 0 && (
          <span
            className="flex items-center gap-1 text-muted"
            title="OneDrive- oder andere Cloud-Dateien, die nur online liegen. Sie werden nicht gelesen, damit kein Download startet."
          >
            <Cloud size={12} /> {formatCount(run.cloudSkipped ?? 0)} nur in der Cloud (übersprungen)
          </span>
        )}
        {run.errorCount > 0 && (
          <button type="button" onClick={() => setOpen((o) => !o)} className="flex items-center gap-1 text-warn hover:underline">
            <AlertTriangle size={12} /> {formatCount(run.errorCount)} nicht lesbar
            <ChevronDown size={12} className={open ? "rotate-180" : ""} />
          </button>
        )}
      </div>
      {open && (
        <ul className="mt-2 max-h-40 overflow-y-auto rounded-md border border-line bg-ink p-2 font-mono text-[11px]">
          {run.errors.map((e, i) => (
            <li key={i} className="truncate" title={`${e.path}\n${e.message}`}>
              <span className="text-white/80">{e.path}</span> · {e.message}
            </li>
          ))}
          {run.errorCount > run.errors.length && <li className="text-dim">… und {formatCount(run.errorCount - run.errors.length)} weitere</li>}
        </ul>
      )}
    </div>
  );
}

function RunPanel({
  dedupe,
  summary,
  scanRunning,
  hasIndex,
  onError,
}: {
  dedupe: DedupeController;
  summary: DuplicateSummary | null;
  scanRunning: boolean;
  hasIndex: boolean;
  onError: (m: string | null) => void;
}) {
  const [minSize, setMinSize] = useState(1);
  const p = dedupe.progress;
  const lastRun = dedupe.finished ?? summary?.lastRun ?? null;

  async function run(action: () => Promise<void>) {
    onError(null);
    try {
      await action();
    } catch (err) {
      onError(errorMessage(err));
    }
  }

  const pct =
    p && p.bytesTotal > 0 ? Math.min(100, (p.bytesDone / p.bytesTotal) * 100) : p && p.filesTotal > 0 ? (p.filesDone / p.filesTotal) * 100 : null;

  return (
    <div className="rounded-2xl border border-line bg-panel p-5">
      <div className="flex flex-wrap items-center gap-x-6 gap-y-3">
        <div className="flex min-w-0 flex-1 flex-col gap-2">
          <Stepper stage={dedupe.running ? (p?.stage ?? "SIZE") : null} running={dedupe.running} />
          {dedupe.running ? (
            <div className="flex flex-col gap-1.5 text-sm">
              <div className="flex items-center gap-2 text-white">
                {dedupe.paused ? <Pause size={16} className="text-warn" /> : <Loader2 size={16} className="animate-spin text-forge" />}
                {dedupe.paused ? "Pausiert" : STAGES.find((s) => s.id === p?.stage)?.hint ?? "Starte …"}
                {p && p.filesTotal > 0 && (
                  <span className="font-mono text-xs text-dim">
                    {formatCount(p.filesDone)} / {formatCount(p.filesTotal)} Dateien
                    {p.bytesTotal > 0 && ` · ${formatBytes(p.bytesDone)} / ${formatBytes(p.bytesTotal)}`}
                  </span>
                )}
              </div>
              <div className="h-1.5 overflow-hidden rounded-full bg-line">
                {pct === null ? (
                  <div className="ff-indeterminate h-full w-1/3 rounded-full bg-forge" />
                ) : (
                  <div className="h-full rounded-full bg-forge transition-[width] duration-200" style={{ width: `${pct}%` }} />
                )}
              </div>
              <div className="flex gap-3 font-mono text-xs text-muted">
                <span className="min-w-0 flex-1 truncate" title={p?.currentPath}>
                  {p?.currentPath || " "}
                </span>
                {p && p.bytesPerSec > 0 && <span className="shrink-0">{formatBytes(p.bytesPerSec)}/s</span>}
                {p?.etaMs != null && <span className="shrink-0">noch ca. {formatDuration(p.etaMs)}</span>}
                {p && p.errors > 0 && <span className="shrink-0 text-warn">{formatCount(p.errors)} Fehler</span>}
              </div>
            </div>
          ) : (
            <div className="flex flex-col gap-1">
              <div className="flex items-center gap-2 text-sm text-white">
                <ShieldCheck size={16} className="text-ok" />
                Nur lesen: Die Suche öffnet Dateien zum Hashen und verändert oder löscht nichts.
              </div>
              {lastRun ? (
                <LastRun run={lastRun} />
              ) : (
                <div className="text-xs text-muted">Noch keine Duplikatsuche gelaufen. Bereits berechnete Hashes werden bei jedem Lauf wiederverwendet.</div>
              )}
            </div>
          )}
        </div>

        <div className="flex items-center gap-2">
          {!dedupe.running ? (
            <>
              <select
                value={minSize}
                onChange={(e) => setMinSize(Number(e.target.value))}
                className="rounded-lg border border-line-hi bg-ink px-2.5 py-2 text-xs text-white"
                title="Kleinere Dateien werden nicht verglichen"
              >
                {MIN_SIZES.map((m) => (
                  <option key={m.bytes} value={m.bytes}>
                    {m.label}
                  </option>
                ))}
              </select>
              <button
                type="button"
                disabled={!hasIndex || scanRunning}
                onClick={() => void run(() => dedupe.start(minSize))}
                title={scanRunning ? "Erst wenn der Scan fertig ist" : !hasIndex ? "Erst scannen" : undefined}
                className="flex items-center gap-2 rounded-xl bg-forge px-5 py-2.5 text-sm font-semibold text-ink forge-glow transition-transform hover:scale-[1.02] disabled:cursor-not-allowed disabled:opacity-35 disabled:shadow-none"
              >
                <Play size={16} /> Duplikate suchen
              </button>
            </>
          ) : (
            <>
              {dedupe.paused ? (
                <button type="button" onClick={() => void run(dedupe.resume)} className="flex items-center gap-2 rounded-xl bg-forge px-4 py-2.5 text-sm font-semibold text-ink">
                  <Play size={16} /> Fortsetzen
                </button>
              ) : (
                <button
                  type="button"
                  onClick={() => void run(dedupe.pause)}
                  className="flex items-center gap-2 rounded-xl border border-line-hi px-4 py-2.5 text-sm text-white hover:bg-panel-hi"
                >
                  <Pause size={16} /> Pause
                </button>
              )}
              <button
                type="button"
                onClick={() => void run(dedupe.cancel)}
                className="flex items-center gap-2 rounded-xl border border-bad/40 px-4 py-2.5 text-sm text-bad hover:bg-bad/10"
              >
                <Square size={14} /> Abbrechen
              </button>
            </>
          )}
        </div>
      </div>
    </div>
  );
}

function RootBars({
  summary,
  selected,
  onSelect,
}: {
  summary: DuplicateSummary;
  selected: number | null;
  onSelect: (id: number | null) => void;
}) {
  const roots = summary.roots.filter((r) => r.totalFiles > 0);
  if (roots.length === 0) return null;
  const max = Math.max(1, ...roots.map((r) => r.duplicateBytes));
  return (
    <div className="rounded-2xl border border-line bg-panel p-4">
      <div className="mb-3 text-[11px] tracking-wider text-dim uppercase">Doppelte Kopien je Laufwerk</div>
      <div className="flex flex-col gap-1">
        {roots.map((r) => {
          const share = percent(r.duplicateBytes, r.totalBytes);
          const active = selected === r.rootId;
          return (
            <button
              key={r.rootId}
              type="button"
              onClick={() => onSelect(active ? null : r.rootId)}
              className={`grid grid-cols-[minmax(140px,220px)_1fr_auto] items-center gap-3 rounded-lg px-2 py-1.5 text-left text-xs transition-colors ${
                active ? "bg-forge/10 ring-1 ring-forge/40" : "hover:bg-panel-hi"
              }`}
              title={active ? "Filter aufheben" : "Nur Gruppen mit Dateien auf diesem Laufwerk zeigen"}
            >
              <span className="flex min-w-0 items-center gap-2">
                <span
                  className={`shrink-0 rounded px-1.5 py-0.5 text-[10px] font-semibold ${
                    r.role === "TARGET" ? "bg-cyan/15 text-cyan" : "bg-forge/15 text-forge"
                  }`}
                >
                  {r.role === "TARGET" ? "ZIEL" : "QUELLE"}
                </span>
                <span className="truncate text-white">{r.displayName}</span>
              </span>
              <span className="h-2 overflow-hidden rounded-full bg-line">
                <span className="block h-full rounded-full bg-forge" style={{ width: `${(r.duplicateBytes / max) * 100}%` }} />
              </span>
              <span className="w-56 text-right font-mono text-muted">
                <span className="text-white">{formatBytes(r.duplicateBytes)}</span> · {formatCount(r.duplicateFiles)} Dateien ·{" "}
                {share.toLocaleString("de-DE", { maximumFractionDigits: 1 })} %
              </span>
            </button>
          );
        })}
      </div>
      <div className="mt-2 text-[11px] text-dim">
        Gezählt werden nur die überzähligen Kopien. Behalten wird zuerst eine Kopie im Ziel-Tresor, dann die aus der Quelle mit höherer Priorität,
        dann die älteste Datei.
      </div>
    </div>
  );
}

function GroupCard({
  group,
  locked,
  onKeep,
  onReset,
}: {
  group: DuplicateGroup;
  locked: boolean;
  onKeep: (fileId: number) => void;
  onReset: (sha: string) => void;
}) {
  const [expanded, setExpanded] = useState(false);
  const files = expanded ? group.files : group.files.slice(0, FILES_COLLAPSED);
  const manual = group.files.some((f) => f.keeperChosenByUser);
  return (
    <div className="mb-2 overflow-hidden rounded-xl border border-line bg-panel">
      <div className="flex flex-wrap items-center gap-x-4 gap-y-1 border-b border-line bg-panel-hi/50 px-3 py-2 text-xs">
        <span className="font-mono text-sm text-white">{formatBytes(group.sizeBytes)}</span>
        <span className="text-muted">
          {formatCount(group.fileCount)} Kopien
          {group.rootCount > 1 && (
            <span className="ml-2 inline-flex items-center gap-1 rounded bg-cyan/10 px-1.5 py-0.5 text-cyan">
              <Network size={11} /> {group.rootCount} Laufwerke
            </span>
          )}
        </span>
        <span className="text-muted">
          einsparbar <span className="font-mono text-forge">{formatBytes(group.wastedBytes)}</span>
        </span>
        <span className="ml-auto font-mono text-[11px] text-dim" title={`SHA-256 ${group.sha256}`}>
          {group.sha256.slice(0, 12)}…
        </span>
        {manual && (
          <button
            type="button"
            disabled={locked}
            onClick={() => onReset(group.sha256)}
            className="flex items-center gap-1 text-[11px] text-muted hover:text-white disabled:opacity-40"
            title="Manuelle Wahl verwerfen, wieder nach Priorität entscheiden"
          >
            <RotateCcw size={11} /> Automatisch
          </button>
        )}
      </div>
      <ul>
        {files.map((f) => (
          <li key={f.id} className="group grid grid-cols-[132px_minmax(90px,160px)_1fr_80px_100px] items-center gap-3 px-3 py-1.5 text-xs hover:bg-panel-hi">
            {f.isKeeper ? (
              <span className="flex items-center gap-1 font-semibold text-ok" title={f.keeperChosenByUser ? "Von dir gewählt" : "Nach Priorität gewählt"}>
                <Crown size={12} /> Behalten{f.keeperChosenByUser && <span className="font-normal text-dim">(manuell)</span>}
              </span>
            ) : (
              <span className="flex items-center gap-1 text-dim">
                <Copy size={12} /> Duplikat
              </span>
            )}
            <span className="flex min-w-0 items-center gap-1.5">
              <span className={`h-1.5 w-1.5 shrink-0 rounded-full ${f.role === "TARGET" ? "bg-cyan" : "bg-forge"}`} />
              <span className="truncate text-muted" title={f.role === "TARGET" ? "Ziel-Tresor" : `Quelle ${f.priority}`}>
                {f.rootName}
              </span>
            </span>
            <span className={`truncate font-mono ${f.isKeeper ? "text-white" : "text-muted"}`} title={f.path}>
              {f.path}
            </span>
            <span className="font-mono text-dim">{formatDate(f.modifiedAt)}</span>
            <span className="flex items-center justify-end gap-1 opacity-60 group-hover:opacity-100">
              {!f.isKeeper && (
                <button
                  type="button"
                  disabled={locked}
                  onClick={() => onKeep(f.id)}
                  className="rounded border border-line-hi px-2 py-0.5 text-[11px] text-white hover:border-ok/60 hover:text-ok disabled:opacity-40"
                  title="Diese Kopie behalten, die anderen als Duplikat markieren"
                >
                  Behalten
                </button>
              )}
              <button
                type="button"
                onClick={() => void revealInExplorer(f.path).catch(() => undefined)}
                className="rounded p-1 text-dim hover:text-white"
                title="Im Explorer zeigen"
              >
                <FolderSearch size={13} />
              </button>
            </span>
          </li>
        ))}
      </ul>
      {group.files.length > FILES_COLLAPSED && (
        <button
          type="button"
          onClick={() => setExpanded((e) => !e)}
          className="w-full border-t border-line py-1 text-[11px] text-muted hover:bg-panel-hi hover:text-white"
        >
          {expanded ? "Weniger zeigen" : `${formatCount(group.files.length - FILES_COLLAPSED)} weitere Kopien zeigen`}
        </button>
      )}
    </div>
  );
}

export default function DuplicatesView({ dedupe, scanVersion, scanRunning, onGoToScan, onChanged }: Props) {
  const [summary, setSummary] = useState<DuplicateSummary | null>(null);
  const [groups, setGroups] = useState<DuplicateGroup[]>([]);
  const [total, setTotal] = useState(0);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [search, setSearch] = useState("");
  const [debounced, setDebounced] = useState("");
  const [crossOnly, setCrossOnly] = useState(false);
  const [rootFilter, setRootFilter] = useState<number | null>(null);
  const [minSize, setMinSize] = useState(0);
  const [reload, setReload] = useState(0);
  const scrollRef = useRef<HTMLDivElement>(null);
  const requestId = useRef(0);

  useEffect(() => {
    const t = window.setTimeout(() => setDebounced(search), 250);
    return () => window.clearTimeout(t);
  }, [search]);

  const filter: GroupFilter = { crossRootOnly: crossOnly, rootId: rootFilter, search: debounced || null, minSize, limit: PAGE };

  // Interim groups published during the SHA-256 stage.
  const interim = dedupe.running ? (dedupe.progress?.resultsVersion ?? 0) : 0;

  // Summary: on mount, after scans, runs and keeper changes.
  useEffect(() => {
    api
      .duplicateSummary()
      .then(setSummary)
      .catch((err) => setError(errorMessage(err)));
  }, [scanVersion, dedupe.version, reload, interim]);

  // First page whenever the filter or data changes.
  useEffect(() => {
    const id = ++requestId.current;
    setLoading(true);
    api
      .duplicateGroups({ ...filter, offset: 0 })
      .then((page) => {
        if (id !== requestId.current) return;
        setGroups(page.groups);
        setTotal(page.total);
        scrollRef.current?.scrollTo({ top: 0 });
      })
      .catch((err) => id === requestId.current && setError(errorMessage(err)))
      .finally(() => id === requestId.current && setLoading(false));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [crossOnly, rootFilter, debounced, minSize, scanVersion, dedupe.version, reload, interim]);

  const loadMore = useCallback(() => {
    if (loading || groups.length >= total) return;
    const id = requestId.current;
    setLoading(true);
    api
      .duplicateGroups({ ...filter, offset: groups.length })
      .then((page) => {
        if (id !== requestId.current) return;
        setGroups((g) => [...g, ...page.groups]);
        setTotal(page.total);
      })
      .catch((err) => setError(errorMessage(err)))
      .finally(() => setLoading(false));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [loading, groups.length, total, crossOnly, rootFilter, debounced, minSize]);

  const virtualizer = useVirtualizer({
    count: groups.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: (i) => 44 + Math.min(groups[i]?.files.length ?? 2, FILES_COLLAPSED) * 30 + 8,
    overscan: 6,
  });
  const items = virtualizer.getVirtualItems();
  const lastIndex = items.length ? items[items.length - 1].index : -1;
  useEffect(() => {
    if (lastIndex >= groups.length - 10) loadMore();
  }, [lastIndex, groups.length, loadMore]);

  const locked = dedupe.running;

  async function keep(fileId: number) {
    setError(null);
    try {
      await api.setKeeper(fileId);
      setReload((r) => r + 1);
      onChanged();
    } catch (err) {
      setError(errorMessage(err));
    }
  }

  async function resetKeeper(sha: string) {
    setError(null);
    try {
      await api.resetKeeper(sha);
      setReload((r) => r + 1);
      onChanged();
    } catch (err) {
      setError(errorMessage(err));
    }
  }

  async function exportCsv() {
    setError(null);
    setNotice(null);
    try {
      const path = await pickCsvTarget("duplicates_report.csv");
      if (!path) return;
      const rows = await api.exportDuplicatesCsv(path);
      setNotice(`${formatCount(rows)} Duplikate nach ${path} exportiert.`);
    } catch (err) {
      setError(errorMessage(err));
    }
  }

  async function changeAction(action: DuplicateAction) {
    setError(null);
    try {
      await api.setDuplicateAction(action);
      setSummary((s) => (s ? { ...s, action } : s));
    } catch (err) {
      setError(errorMessage(err));
    }
  }

  const hasIndex = (summary?.roots ?? []).some((r) => r.totalFiles > 0);
  const filtered = crossOnly || rootFilter !== null || debounced !== "" || minSize > 0;
  const action = ACTIONS.find((a) => a.id === summary?.action) ?? ACTIONS[0];

  if (summary && !hasIndex) {
    return (
      <div className="mx-auto flex max-w-xl flex-col items-center gap-4 p-16 text-center">
        <ScanLine size={40} className="text-forge" />
        <h2 className="text-lg font-semibold text-white">Noch kein Index</h2>
        <p className="text-sm text-muted">Die Duplikatsuche arbeitet auf dem Scan-Index. Bitte zuerst Quellen und Ziel scannen.</p>
        <button type="button" onClick={onGoToScan} className="rounded-xl bg-forge px-5 py-2.5 text-sm font-semibold text-ink">
          Zu „Laufwerke &amp; Scan“
        </button>
      </div>
    );
  }

  return (
    <div className="flex h-full flex-col gap-4 p-6">
      <RunPanel dedupe={dedupe} summary={summary} scanRunning={scanRunning} hasIndex={hasIndex} onError={setError} />

      {error && (
        <div className="flex items-center gap-2 rounded-xl border border-bad/40 bg-bad/10 px-4 py-2 text-sm text-bad">
          <AlertTriangle size={14} /> {error}
          <button type="button" className="ml-auto" onClick={() => setError(null)} aria-label="Schließen">
            <X size={14} />
          </button>
        </div>
      )}
      {notice && (
        <div className="flex items-center gap-2 rounded-xl border border-ok/40 bg-ok/10 px-4 py-2 text-sm text-ok">
          <CheckCircle2 size={14} /> <span className="truncate">{notice}</span>
          <button type="button" className="ml-auto" onClick={() => setNotice(null)} aria-label="Schließen">
            <X size={14} />
          </button>
        </div>
      )}

      <div className="grid shrink-0 grid-cols-2 gap-3 xl:grid-cols-4">
        <Kpi icon={<FileDown size={13} />} label="Einsparbar" value={summary ? formatBytes(summary.reclaimableBytes) : "–"} sub="Platz, den die Duplikate belegen" accent />
        <Kpi
          icon={<Layers size={13} />}
          label="Duplikatgruppen"
          value={summary ? formatCount(summary.groups) : "–"}
          sub="Inhalte, die mehrfach vorkommen"
        />
        <Kpi
          icon={<Copy size={13} />}
          label="Überzählige Dateien"
          value={summary ? formatCount(summary.duplicateFiles) : "–"}
          sub={
            summary?.action === "QUARANTINE"
              ? "landen bei der Konsolidierung in 99_Quarantine"
              : summary?.action === "HARDLINK"
                ? "werden bei der Konsolidierung als Hardlink angelegt"
                : "werden bei der Konsolidierung übersprungen"
          }
        />
        <Kpi
          icon={<Network size={13} />}
          label="Laufwerksübergreifend"
          value={summary ? formatCount(summary.crossRootGroups) : "–"}
          sub={summary ? `${formatBytes(summary.crossRootBytes)} auf mehreren Laufwerken` : undefined}
        />
      </div>

      <div className="grid shrink-0 gap-3 xl:grid-cols-[1fr_340px]">
        {summary && <RootBars summary={summary} selected={rootFilter} onSelect={setRootFilter} />}
        <div className="rounded-2xl border border-line bg-panel p-4">
          <div className="mb-2 text-[11px] tracking-wider text-dim uppercase">Bei der Konsolidierung</div>
          <select
            value={action.id}
            onChange={(e) => void changeAction(e.target.value as DuplicateAction)}
            className="w-full rounded-lg border border-line-hi bg-ink px-2.5 py-2 text-sm text-white"
          >
            {ACTIONS.map((a) => (
              <option key={a.id} value={a.id}>
                {a.label}
              </option>
            ))}
          </select>
          <p className="mt-2 text-xs text-muted">{action.hint}</p>
          <p className="mt-1 text-[11px] text-dim">Quelldateien bleiben immer unangetastet. Ausgeführt wird erst in „5. Vorschau &amp; Start“.</p>
          <button
            type="button"
            onClick={() => void exportCsv()}
            disabled={!summary || summary.duplicateFiles === 0}
            className="mt-3 flex w-full items-center justify-center gap-2 rounded-lg border border-line-hi px-3 py-2 text-xs text-white hover:bg-panel-hi disabled:opacity-40"
          >
            <FileDown size={14} /> duplicates_report.csv exportieren
          </button>
        </div>
      </div>

      <div className="flex min-h-[320px] flex-1 flex-col">
        <div className="mb-2 flex shrink-0 flex-wrap items-center gap-2">
          <div className="relative min-w-[240px] flex-1">
            <Search size={14} className="absolute top-1/2 left-3 -translate-y-1/2 text-dim" />
            <input
              value={search}
              onChange={(e) => setSearch(e.target.value)}
              placeholder="Pfad oder Dateiname suchen …"
              className="w-full rounded-lg border border-line-hi bg-ink py-2 pr-3 pl-9 font-mono text-xs text-white placeholder:font-sans placeholder:text-dim"
            />
          </div>
          <button
            type="button"
            onClick={() => setCrossOnly((c) => !c)}
            className={`flex items-center gap-1.5 rounded-lg border px-3 py-2 text-xs ${
              crossOnly ? "border-cyan/50 bg-cyan/10 text-cyan" : "border-line-hi text-muted hover:text-white"
            }`}
          >
            <Network size={13} /> Nur laufwerksübergreifend
          </button>
          <select
            value={minSize}
            onChange={(e) => setMinSize(Number(e.target.value))}
            className="rounded-lg border border-line-hi bg-ink px-2.5 py-2 text-xs text-white"
          >
            <option value={0}>Jede Größe</option>
            {MIN_SIZES.slice(1).map((m) => (
              <option key={m.bytes} value={m.bytes}>
                {m.label}
              </option>
            ))}
          </select>
          {rootFilter !== null && (
            <button
              type="button"
              onClick={() => setRootFilter(null)}
              className="flex items-center gap-1 rounded-lg border border-forge/50 bg-forge/10 px-3 py-2 text-xs text-forge"
            >
              {summary?.roots.find((r) => r.rootId === rootFilter)?.displayName} <X size={12} />
            </button>
          )}
          <span className="ml-auto font-mono text-xs text-muted">
            {loading && <Loader2 size={12} className="mr-1 inline animate-spin" />}
            {formatCount(total)} Gruppen
          </span>
        </div>

        <div ref={scrollRef} className="min-h-0 flex-1 overflow-y-auto pr-1">
          {groups.length === 0 && !loading && (
            <div className="rounded-xl border border-dashed border-line-hi p-10 text-center text-sm text-muted">
              {filtered
                ? "Keine Gruppe passt zu den Filtern."
                : dedupe.running
                  ? "Die Suche läuft. Bestätigte Gruppen erscheinen hier nach und nach, die größten zuerst."
                  : summary?.lastRun
                  ? "Keine Duplikate gefunden."
                  : "Noch keine Duplikatsuche gelaufen. Starte sie oben."}
            </div>
          )}
          <div style={{ height: virtualizer.getTotalSize(), position: "relative" }}>
            {items.map((vi) => {
              const g = groups[vi.index];
              return (
                <div
                  key={g.sha256}
                  data-index={vi.index}
                  ref={virtualizer.measureElement}
                  className="absolute inset-x-0"
                  style={{ transform: `translateY(${vi.start}px)` }}
                >
                  <GroupCard group={g} locked={locked} onKeep={(id) => void keep(id)} onReset={(sha) => void resetKeeper(sha)} />
                </div>
              );
            })}
          </div>
        </div>
      </div>
    </div>
  );
}
