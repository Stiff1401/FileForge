import { useVirtualizer } from "@tanstack/react-virtual";
import {
  AlertTriangle,
  ArrowRight,
  CheckCircle2,
  ClipboardList,
  Cloud,
  Copy,
  FileDown,
  FolderInput,
  HardDrive,
  History,
  Layers,
  Loader2,
  Pause,
  Play,
  RotateCcw,
  ScanLine,
  Search,
  ShieldCheck,
  Square,
  Trash2,
  Undo2,
  X,
} from "lucide-react";
import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import type { MigrateController } from "../hooks/useMigrate";
import { api, errorMessage, pickCsvTarget } from "../lib/api";
import { formatBytes, formatCount, formatDate, formatDuration, percent } from "../lib/format";
import type { ItemRow, ItemStatus, MigrationOptions, PlanStatus, PlanSummary, Root, RunRow, RunStatus } from "../lib/types";

interface Props {
  migrate: MigrateController;
  /** Another disk job (scan, duplicate search, classification) is running. */
  otherJobRunning: boolean;
  scanVersion: number;
  onGoTo: (view: "drives" | "duplicates" | "rules") => void;
  onChanged: () => void;
}

const PAGE = 300;
const ROW_HEIGHT = 46;

const PLAN_STATUS: Record<PlanStatus, { label: string; cls: string; hint: string }> = {
  NEW: { label: "Neu", cls: "bg-ok/15 text-ok", hint: "Wird unter dem Originalnamen kopiert" },
  RENAMED: { label: "Umbenannt", cls: "bg-cyan/15 text-cyan", hint: "Neuer Name aus der Vorlage oder wegen gleichem Namen mit Zusatz (2)" },
  CONFLICT: { label: "Konflikt", cls: "bg-warn/15 text-warn", hint: "Im Ziel liegt schon eine Datei mit diesem Namen; sie wird nie überschrieben" },
  DUPLICATE: { label: "Duplikat", cls: "bg-forge/15 text-forge", hint: "Inhalt existiert schon (SHA-256); Aktion laut Einstellung in „3. Duplikate“" },
  EXCLUDED: { label: "Ausgeschlossen", cls: "bg-line-hi text-muted", hint: "In der TreeSize-Ansicht ausgeschlossen" },
};

const ITEM_STATUS: Record<ItemStatus, { label: string; cls: string }> = {
  PENDING: { label: "offen", cls: "text-dim" },
  DONE: { label: "kopiert", cls: "text-ok" },
  SKIPPED: { label: "übersprungen", cls: "text-muted" },
  ERROR: { label: "Fehler", cls: "text-bad" },
  ROLLED_BACK: { label: "entfernt", cls: "text-warn" },
};

const RUN_STATUS: Record<RunStatus, { label: string; cls: string }> = {
  SIMULATED: { label: "Dry-Run", cls: "bg-cyan/15 text-cyan" },
  RUNNING: { label: "Läuft", cls: "bg-forge/15 text-forge" },
  INTERRUPTED: { label: "Unterbrochen", cls: "bg-warn/15 text-warn" },
  COMPLETED: { label: "Fertig", cls: "bg-ok/15 text-ok" },
  FAILED: { label: "Gestoppt", cls: "bg-bad/15 text-bad" },
  ROLLED_BACK: { label: "Rückgängig", cls: "bg-line-hi text-muted" },
};

const DUP_ACTION_LABEL: Record<string, string> = {
  SKIP: "überspringen",
  QUARANTINE: "nach 99_Quarantine kopieren",
  HARDLINK: "als Hardlink anlegen",
};

function Kpi({ icon, label, value, sub, tone }: { icon: ReactNode; label: string; value: string; sub?: ReactNode; tone?: "forge" | "warn" | "bad" }) {
  const color = tone === "forge" ? "text-forge" : tone === "warn" ? "text-warn" : tone === "bad" ? "text-bad" : "text-white";
  return (
    <div className="rounded-2xl border border-line bg-panel p-4">
      <div className="flex items-center gap-2 text-[11px] tracking-wider text-dim uppercase">
        {icon}
        {label}
      </div>
      <div className={`mt-1 font-mono text-2xl ${color}`}>{value}</div>
      {sub && <div className="mt-0.5 text-xs text-muted">{sub}</div>}
    </div>
  );
}

function Btn({ children, onClick, disabled, primary, danger, title }: { children: ReactNode; onClick: () => void; disabled?: boolean; primary?: boolean; danger?: boolean; title?: string }) {
  const style = primary
    ? "bg-forge font-semibold text-ink hover:bg-forge-soft"
    : danger
      ? "border border-bad/40 text-bad hover:bg-bad/10"
      : "border border-line-hi text-white hover:bg-panel-hi";
  return (
    <button
      type="button"
      onClick={onClick}
      disabled={disabled}
      title={title}
      className={`flex items-center gap-1.5 rounded-lg px-3 py-1.5 text-xs transition-colors disabled:cursor-not-allowed disabled:opacity-35 ${style}`}
    >
      {children}
    </button>
  );
}

function Confirm({
  title,
  children,
  confirmLabel,
  danger,
  onConfirm,
  onClose,
}: {
  title: string;
  children: ReactNode;
  confirmLabel: string;
  danger?: boolean;
  onConfirm: () => void;
  onClose: () => void;
}) {
  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-6" onClick={onClose}>
      <div className="w-full max-w-lg rounded-2xl border border-line-hi bg-panel p-6 shadow-2xl" onClick={(e) => e.stopPropagation()} role="dialog" aria-modal="true">
        <div className="flex items-start gap-3">
          <h3 className="flex-1 text-base font-semibold text-white">{title}</h3>
          <button type="button" onClick={onClose} className="text-muted hover:text-white" aria-label="Schließen">
            <X size={16} />
          </button>
        </div>
        <div className="mt-3 text-sm leading-relaxed text-muted">{children}</div>
        <div className="mt-6 flex justify-end gap-2">
          <Btn onClick={onClose}>Abbrechen</Btn>
          <button
            type="button"
            onClick={onConfirm}
            className={`rounded-lg px-4 py-1.5 text-xs font-semibold ${danger ? "bg-bad text-white hover:bg-bad/90" : "bg-forge text-ink hover:bg-forge-soft"}`}
          >
            {confirmLabel}
          </button>
        </div>
      </div>
    </div>
  );
}

// ---------------------------------------------------------------------------
// Progress
// ---------------------------------------------------------------------------

function ProgressPanel({ migrate, onError }: { migrate: MigrateController; onError: (m: string | null) => void }) {
  const p = migrate.progress;
  const rollback = p?.kind === "ROLLBACK";
  const pct = p ? (p.bytesTotal > 0 ? percent(p.bytesDone, p.bytesTotal) : percent(p.filesDone, p.filesTotal)) : null;
  async function run(a: () => Promise<void>) {
    onError(null);
    try {
      await a();
    } catch (e) {
      onError(errorMessage(e));
    }
  }
  return (
    <div className="rounded-2xl border border-forge/30 bg-panel p-5">
      <div className="flex flex-wrap items-center gap-x-6 gap-y-3">
        <div className="flex min-w-0 flex-1 flex-col gap-1.5 text-sm">
          <div className="flex flex-wrap items-center gap-2 text-white">
            {migrate.paused ? <Pause size={16} className="text-warn" /> : <Loader2 size={16} className="animate-spin text-forge" />}
            {migrate.paused ? "Pausiert" : rollback ? "Mache Lauf rückgängig …" : `${p?.phase || "Kopiere"} …`}
            {p && (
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
              <div className={`h-full rounded-full transition-[width] duration-200 ${rollback ? "bg-warn" : "bg-forge"}`} style={{ width: `${pct}%` }} />
            )}
          </div>
          <div className="flex gap-3 font-mono text-xs text-muted">
            <span className="min-w-0 flex-1 truncate" title={p?.currentPath}>
              {p?.currentPath || " "}
            </span>
            {p && p.bytesPerSec > 0 && <span className="shrink-0">{formatBytes(p.bytesPerSec)}/s</span>}
            {p?.etaMs != null && <span className="shrink-0">noch ca. {formatDuration(p.etaMs)}</span>}
            {p && p.errors > 0 && <span className="shrink-0 text-bad">{formatCount(p.errors)} Fehler</span>}
          </div>
        </div>
        <div className="flex items-center gap-2">
          {migrate.paused ? (
            <button type="button" onClick={() => void run(migrate.resume)} className="flex items-center gap-2 rounded-xl bg-forge px-4 py-2.5 text-sm font-semibold text-ink">
              <Play size={16} /> Fortsetzen
            </button>
          ) : (
            <button type="button" onClick={() => void run(migrate.pause)} className="flex items-center gap-2 rounded-xl border border-line-hi px-4 py-2.5 text-sm text-white hover:bg-panel-hi">
              <Pause size={16} /> Pause
            </button>
          )}
          <button type="button" onClick={() => void run(migrate.cancel)} className="flex items-center gap-2 rounded-xl border border-bad/40 px-4 py-2.5 text-sm text-bad hover:bg-bad/10">
            <Square size={14} /> Abbrechen
          </button>
        </div>
      </div>
      {!rollback && (
        <div className="mt-3 flex items-center gap-2 text-xs text-muted">
          <ShieldCheck size={13} className="text-ok" /> Quellen werden nur gelesen. Jede Kopie entsteht erst als .fileforge-part und wird erst nach vollständigem Schreiben umbenannt.
        </div>
      )}
    </div>
  );
}

// ---------------------------------------------------------------------------
// Item table
// ---------------------------------------------------------------------------

function ItemTable({ runId, executed, reloadKey }: { runId: number; executed: boolean; reloadKey: number }) {
  const [planStatus, setPlanStatus] = useState<PlanStatus | null>(null);
  const [status, setStatus] = useState<ItemStatus | null>(null);
  const [search, setSearch] = useState("");
  const [debounced, setDebounced] = useState("");
  const [rows, setRows] = useState<ItemRow[]>([]);
  const [total, setTotal] = useState(0);
  const [loading, setLoading] = useState(false);
  const scrollRef = useRef<HTMLDivElement>(null);
  const loadingMore = useRef(false);

  useEffect(() => {
    const t = window.setTimeout(() => setDebounced(search.trim()), 300);
    return () => window.clearTimeout(t);
  }, [search]);

  useEffect(() => {
    let alive = true;
    setLoading(true);
    api
      .migrationItems({ runId, planStatus, status, search: debounced || null, offset: 0, limit: PAGE })
      .then((p) => {
        if (!alive) return;
        setRows(p.items);
        setTotal(p.total);
        scrollRef.current?.scrollTo(0, 0);
      })
      .catch(() => alive && setRows([]))
      .finally(() => alive && setLoading(false));
    return () => {
      alive = false;
    };
  }, [runId, planStatus, status, debounced, reloadKey]);

  const loadMore = useCallback(() => {
    if (loadingMore.current || rows.length >= total) return;
    loadingMore.current = true;
    api
      .migrationItems({ runId, planStatus, status, search: debounced || null, offset: rows.length, limit: PAGE })
      .then((p) => setRows((r) => [...r, ...p.items]))
      .catch(() => undefined)
      .finally(() => (loadingMore.current = false));
  }, [rows.length, total, runId, planStatus, status, debounced]);

  const virtualizer = useVirtualizer({ count: rows.length, getScrollElement: () => scrollRef.current, estimateSize: () => ROW_HEIGHT, overscan: 12 });
  const vItems = virtualizer.getVirtualItems();
  const lastIndex = vItems.length ? vItems[vItems.length - 1].index : -1;
  useEffect(() => {
    if (lastIndex >= rows.length - 30) loadMore();
  }, [lastIndex, rows.length, loadMore]);

  const chip = (active: boolean) =>
    `rounded-full border px-2.5 py-1 text-[11px] transition-colors ${active ? "border-forge/50 bg-forge/15 text-forge" : "border-line-hi text-muted hover:text-white"}`;

  return (
    <section className="rounded-2xl border border-line bg-panel">
      <header className="flex flex-wrap items-center gap-2 border-b border-line px-4 py-3">
        <ClipboardList size={16} className="text-forge" />
        <h2 className="mr-2 text-sm font-semibold text-white">Migrationsplan</h2>
        <button type="button" className={chip(planStatus === null)} onClick={() => setPlanStatus(null)}>
          Alle
        </button>
        {(Object.keys(PLAN_STATUS) as PlanStatus[]).map((k) => (
          <button key={k} type="button" className={chip(planStatus === k)} onClick={() => setPlanStatus(planStatus === k ? null : k)} title={PLAN_STATUS[k].hint}>
            {PLAN_STATUS[k].label}
          </button>
        ))}
        {executed && (
          <select
            value={status ?? ""}
            onChange={(e) => setStatus((e.target.value || null) as ItemStatus | null)}
            className="rounded-lg border border-line-hi bg-ink px-2 py-1 text-[11px] text-white"
            aria-label="Ergebnis filtern"
          >
            <option value="">Jedes Ergebnis</option>
            {(Object.keys(ITEM_STATUS) as ItemStatus[]).map((k) => (
              <option key={k} value={k}>
                {ITEM_STATUS[k].label}
              </option>
            ))}
          </select>
        )}
        <div className="ml-auto flex items-center gap-2 rounded-lg border border-line-hi bg-ink px-2.5 py-1.5">
          <Search size={13} className="text-dim" />
          <input value={search} onChange={(e) => setSearch(e.target.value)} placeholder="Pfad suchen …" className="w-56 bg-transparent text-xs text-white placeholder:text-dim focus:outline-none" />
        </div>
        <span className="font-mono text-[11px] text-dim">{loading ? "…" : `${formatCount(total)} Einträge`}</span>
      </header>
      <div className="grid grid-cols-[96px_minmax(0,1fr)_minmax(0,1fr)_120px_84px_84px] gap-3 border-b border-line px-4 py-2 text-[10.5px] tracking-wider text-dim uppercase">
        <span>Status</span>
        <span>Quelle</span>
        <span>Ziel</span>
        <span>Kategorie</span>
        <span className="text-right">Größe</span>
        <span>{executed ? "Ergebnis" : ""}</span>
      </div>
      <div ref={scrollRef} className="h-[460px] overflow-y-auto">
        {rows.length === 0 && !loading ? (
          <div className="p-6 text-center text-xs text-dim">Keine Einträge für diesen Filter.</div>
        ) : (
          <div style={{ height: virtualizer.getTotalSize(), position: "relative" }}>
            {vItems.map((v) => {
              const r = rows[v.index];
              const ps = PLAN_STATUS[r.planStatus];
              const st = ITEM_STATUS[r.status];
              const skipped = r.action !== "COPY" && r.action !== "HARDLINK";
              return (
                <div
                  key={r.id}
                  className="absolute inset-x-0 grid grid-cols-[96px_minmax(0,1fr)_minmax(0,1fr)_120px_84px_84px] items-center gap-3 border-b border-line/60 px-4 text-xs hover:bg-panel-hi"
                  style={{ top: v.start, height: ROW_HEIGHT }}
                >
                  <span className={`w-fit rounded px-1.5 py-0.5 text-[10.5px] font-semibold ${ps.cls}`} title={ps.hint}>
                    {ps.label}
                  </span>
                  <span className="truncate font-mono text-[11px] text-muted" title={r.sourcePath}>
                    {r.sourcePath}
                  </span>
                  <span className={`flex min-w-0 items-center gap-1 font-mono text-[11px] ${skipped ? "text-dim line-through decoration-dim/50" : "text-white"}`} title={r.targetPath}>
                    <ArrowRight size={11} className={`shrink-0 ${skipped ? "text-dim" : "text-forge"}`} />
                    <span className="truncate">
                      {r.action === "HARDLINK" && "🔗 "}
                      {r.targetPath || "–"}
                    </span>
                  </span>
                  <span className="truncate text-muted">{r.category}</span>
                  <span className="text-right font-mono text-muted">{formatBytes(r.sizeBytes)}</span>
                  <span className={`truncate ${executed ? st.cls : "text-dim"}`} title={r.message ?? undefined}>
                    {executed ? st.label : ""}
                    {r.message && executed ? " ⓘ" : ""}
                  </span>
                </div>
              );
            })}
          </div>
        )}
      </div>
    </section>
  );
}

// ---------------------------------------------------------------------------
// View
// ---------------------------------------------------------------------------

export default function PreviewStartView({ migrate, otherJobRunning, scanVersion, onGoTo, onChanged }: Props) {
  const [target, setTarget] = useState<Root | null | undefined>(undefined);
  const [options, setOptions] = useState<MigrationOptions>({ conflictPolicy: "RENAME", verify: true });
  const [runs, setRuns] = useState<RunRow[]>([]);
  const [selected, setSelected] = useState<number | null>(null);
  const [summary, setSummary] = useState<PlanSummary | null>(null);
  const [planning, setPlanning] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [confirm, setConfirm] = useState<{ kind: "copy" | "rollback"; run: RunRow } | null>(null);
  const [reloadKey, setReloadKey] = useState(0);

  const loadRuns = useCallback(async () => {
    const list = await api.migrationRuns();
    setRuns(list);
    setSelected((s) => (s !== null && list.some((r) => r.id === s) ? s : (list[0]?.id ?? null)));
  }, []);

  useEffect(() => {
    api
      .listRoots()
      .then((r) => setTarget(r.find((x) => x.role === "TARGET") ?? null))
      .catch(() => setTarget(null));
    api.migrationOptions().then(setOptions).catch(() => undefined);
    loadRuns().catch((e) => setError(errorMessage(e)));
  }, [loadRuns, scanVersion]);

  // Reload after a copy/rollback finishes, and refresh counts while it runs.
  useEffect(() => {
    loadRuns().catch(() => undefined);
    setReloadKey((k) => k + 1);
  }, [migrate.version, loadRuns]);

  useEffect(() => {
    if (!migrate.running) return;
    const t = window.setInterval(() => {
      loadRuns().catch(() => undefined);
      setReloadKey((k) => k + 1);
    }, 5000);
    return () => window.clearInterval(t);
  }, [migrate.running, loadRuns]);

  useEffect(() => {
    if (selected === null) {
      setSummary(null);
      return;
    }
    let alive = true;
    api
      .planSummary(selected)
      .then((s) => alive && setSummary(s))
      .catch((e) => alive && setError(errorMessage(e)));
    return () => {
      alive = false;
    };
  }, [selected, reloadKey, runs]);

  async function makePlan() {
    setPlanning(true);
    setError(null);
    setNotice(null);
    try {
      const s = await api.planMigration(options);
      await loadRuns();
      setSelected(s.run.id);
      setSummary(s);
      setReloadKey((k) => k + 1);
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setPlanning(false);
    }
  }

  async function doConfirm() {
    if (!confirm) return;
    const { kind, run } = confirm;
    setConfirm(null);
    setError(null);
    setNotice(null);
    try {
      if (kind === "copy") await migrate.start(run.id);
      else await migrate.rollback(run.id);
      setSelected(run.id);
      await loadRuns();
    } catch (e) {
      setError(errorMessage(e));
    }
  }

  async function exportCsv(run: RunRow) {
    setError(null);
    try {
      const path = await pickCsvTarget(`fileforge_lauf_${run.id}.csv`, "Migrationsbericht speichern");
      if (!path) return;
      const n = await api.exportMigrationCsv(run.id, path);
      setNotice(`${formatCount(n)} Zeilen nach ${path} geschrieben.`);
    } catch (e) {
      setError(errorMessage(e));
    }
  }

  async function removeRun(run: RunRow) {
    setError(null);
    try {
      await api.deleteMigrationRun(run.id);
      await loadRuns();
    } catch (e) {
      setError(errorMessage(e));
    }
  }

  useEffect(() => {
    if (migrate.finished) onChanged();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [migrate.finished]);

  if (target === null) {
    return (
      <div className="mx-auto flex max-w-xl flex-col items-center gap-4 px-6 py-24 text-center">
        <HardDrive size={40} className="text-forge" />
        <h2 className="text-lg font-semibold text-white">Kein Ziel-Tresor festgelegt</h2>
        <p className="text-sm text-muted">Für die Vorschau braucht FileForge ein Ziel, in das konsolidiert wird. Lege es unter „Laufwerke &amp; Scan“ fest und scanne es einmal.</p>
        <button type="button" onClick={() => onGoTo("drives")} className="rounded-xl bg-forge px-5 py-2.5 text-sm font-semibold text-ink">
          Zu Laufwerke &amp; Scan
        </button>
      </div>
    );
  }

  const run = summary?.run ?? null;
  const executed = !!run && run.status !== "SIMULATED";
  const busy = migrate.running || otherJobRunning;
  const free = summary?.targetFreeBytes ?? null;
  const tooBig = run && free !== null && run.status === "SIMULATED" && run.copyBytes > free;
  const maxCat = Math.max(1, ...(summary?.byCategory.map((c) => c.bytes) ?? [1]));
  const canResume = (r: RunRow) => r.status === "INTERRUPTED" || r.status === "FAILED" || (r.status === "COMPLETED" && r.errorCount > 0);
  const canRollback = (r: RunRow) => r.status === "COMPLETED" || r.status === "INTERRUPTED" || r.status === "FAILED";

  return (
    <div className="mx-auto flex max-w-[1500px] flex-col gap-5 p-6">
      {/* Plan bar */}
      <div className="rounded-2xl border border-line bg-panel p-5">
        <div className="flex flex-wrap items-center gap-x-6 gap-y-4">
          <div className="flex min-w-0 flex-1 flex-col gap-1">
            <div className="flex items-center gap-2 text-sm text-white">
              <FolderInput size={16} className="text-cyan" />
              Ziel-Tresor <span className="truncate font-mono text-cyan">{target?.path ?? "…"}</span>
              {free !== null && <span className="font-mono text-xs text-muted">· {formatBytes(free)} frei</span>}
            </div>
            <div className="text-xs text-muted">
              Der Dry-Run berechnet für jede Datei den Zielpfad aus dem Blueprint in „4. Sortier-Regeln“ und verändert nichts auf der Platte. Kopiert wird erst nach „Kopieren starten“; Quellen werden nie gelöscht.
            </div>
          </div>
          <label className="flex items-center gap-2 text-xs text-muted">
            Bei vorhandener Datei
            <select
              value={options.conflictPolicy}
              onChange={(e) => setOptions({ ...options, conflictPolicy: e.target.value as MigrationOptions["conflictPolicy"] })}
              className="rounded-lg border border-line-hi bg-ink px-2 py-1.5 text-xs text-white"
            >
              <option value="RENAME">Mit (2) daneben kopieren</option>
              <option value="SKIP">Nicht kopieren</option>
            </select>
          </label>
          <label className="flex items-center gap-2 text-xs text-muted" title="Liest jede Kopie noch einmal und vergleicht die SHA-256-Prüfsumme mit der Quelle. Kostet Zeit, gibt aber Sicherheit.">
            <input type="checkbox" checked={options.verify} onChange={(e) => setOptions({ ...options, verify: e.target.checked })} className="accent-[#ff6b2b]" />
            Kopien prüfen (SHA-256)
          </label>
          <button
            type="button"
            disabled={busy || planning || !target}
            onClick={() => void makePlan()}
            title={busy ? "Erst wenn der laufende Vorgang fertig ist" : undefined}
            className="flex items-center gap-2 rounded-xl border border-forge/60 px-5 py-2.5 text-sm font-semibold text-forge transition-colors hover:bg-forge/10 disabled:cursor-not-allowed disabled:opacity-35"
          >
            {planning ? <Loader2 size={16} className="animate-spin" /> : <ScanLine size={16} />}
            {runs.some((r) => r.status === "SIMULATED") ? "Dry-Run neu erstellen" : "Dry-Run erstellen"}
          </button>
        </div>
      </div>

      {error && (
        <div className="flex items-start gap-2 rounded-xl border border-bad/30 bg-bad/10 px-4 py-2.5 text-sm text-bad">
          <AlertTriangle size={16} className="mt-0.5 shrink-0" /> {error}
        </div>
      )}
      {notice && (
        <div className="flex items-center gap-2 rounded-xl border border-ok/30 bg-ok/10 px-4 py-2.5 text-sm text-ok">
          <CheckCircle2 size={16} /> {notice}
        </div>
      )}
      {migrate.running && <ProgressPanel migrate={migrate} onError={setError} />}
      {!migrate.running && migrate.finished && (
        <div className={`flex flex-wrap items-center gap-2 rounded-xl border px-4 py-2.5 text-sm ${migrate.finished.failed ? "border-bad/30 bg-bad/10 text-bad" : "border-ok/30 bg-ok/10 text-ok"}`}>
          {migrate.finished.failed ? <AlertTriangle size={16} /> : <CheckCircle2 size={16} />}
          {migrate.finished.kind === "ROLLBACK" ? "Rückgängig machen" : "Kopieren"} {migrate.finished.cancelled ? "abgebrochen" : migrate.finished.failed ? `gestoppt: ${migrate.finished.failed}` : "abgeschlossen"} ·{" "}
          <span className="font-mono text-xs">
            {formatCount(migrate.finished.filesDone)} Dateien · {formatBytes(migrate.finished.bytesDone)} · {formatDuration(migrate.finished.durationMs)}
            {migrate.finished.errors > 0 && ` · ${formatCount(migrate.finished.errors)} Fehler`}
            {migrate.finished.skipped > 0 && ` · ${formatCount(migrate.finished.skipped)} übersprungen`}
          </span>
        </div>
      )}

      {summary && run && (
        <>
          {run.status === "SIMULATED" && (summary.stale || summary.dedupeMissing || summary.unclassified > 0 || tooBig) && (
            <div className="flex flex-col gap-1.5 rounded-xl border border-warn/30 bg-warn/10 px-4 py-3 text-xs text-warn">
              {tooBig && (
                <div className="flex items-center gap-2 font-semibold">
                  <AlertTriangle size={13} /> Im Ziel ist nicht genug Platz: {formatBytes(run.copyBytes)} nötig, {formatBytes(free ?? 0)} frei.
                </div>
              )}
              {summary.stale && (
                <div className="flex items-center gap-2">
                  <AlertTriangle size={13} /> Seit diesem Dry-Run wurde neu gescannt. Bitte den Dry-Run neu erstellen.
                </div>
              )}
              {summary.dedupeMissing && (
                <div className="flex items-center gap-2">
                  <AlertTriangle size={13} /> Es lief noch keine Duplikatsuche, doppelte Dateien würden mehrfach kopiert.
                  <button type="button" className="underline" onClick={() => onGoTo("duplicates")}>
                    Zu „3. Duplikate“
                  </button>
                </div>
              )}
              {summary.unclassified > 0 && (
                <div className="flex items-center gap-2">
                  <AlertTriangle size={13} /> {formatCount(summary.unclassified)} Dateien sind noch nicht analysiert und landen ohne Ausrichtung/Kategorie im Ziel.
                  <button type="button" className="underline" onClick={() => onGoTo("rules")}>
                    Zu „4. Sortier-Regeln“
                  </button>
                </div>
              )}
            </div>
          )}

          <div className="grid gap-4 md:grid-cols-2 xl:grid-cols-4">
            <Kpi
              icon={<Copy size={13} />}
              label={executed ? "Kopiert" : "Zu kopieren"}
              value={executed ? `${formatCount(run.copiedFiles)} / ${formatCount(run.copyFiles)}` : formatCount(run.copyFiles)}
              sub={executed ? `${formatBytes(run.bytesTransferred)} von ${formatBytes(run.copyBytes)}` : `eindeutige Dateien · ${formatBytes(run.copyBytes)}`}
              tone="forge"
            />
            <div className="rounded-2xl border border-line bg-panel p-4">
              <div className="flex items-center gap-2 text-[11px] tracking-wider text-dim uppercase">
                <HardDrive size={13} /> Platz im Ziel
              </div>
              <div className={`mt-1 font-mono text-2xl ${tooBig ? "text-bad" : "text-white"}`}>{formatBytes(run.copyBytes)}</div>
              {free !== null ? (
                <>
                  <div className="mt-1.5 h-1.5 overflow-hidden rounded-full bg-line">
                    <div className={`h-full rounded-full ${tooBig ? "bg-bad" : "bg-cyan"}`} style={{ width: `${Math.min(100, percent(run.copyBytes, free))}%` }} />
                  </div>
                  <div className="mt-1 text-xs text-muted">
                    {formatBytes(free)} frei · {free > 0 ? `${Math.round(percent(run.copyBytes, free))} % davon nötig` : "–"}
                  </div>
                </>
              ) : (
                <div className="mt-0.5 text-xs text-muted">Freier Platz unbekannt (Netzlaufwerk?)</div>
              )}
            </div>
            <Kpi
              icon={<Layers size={13} />}
              label="Duplikate übersprungen"
              value={formatCount(run.skippedDuplicates)}
              sub={`${formatBytes(run.duplicateBytes)} gespart · Aktion: ${DUP_ACTION_LABEL[run.duplicateAction] ?? run.duplicateAction}`}
            />
            <Kpi
              icon={<AlertTriangle size={13} />}
              label="Konflikte / ausgeschlossen"
              value={`${formatCount(summary.conflicts)} / ${formatCount(summary.excludedFiles)}`}
              sub={run.conflictPolicy === "RENAME" ? "Konflikte werden mit (2) daneben kopiert" : "Konflikte werden nicht kopiert"}
              tone={summary.conflicts > 0 ? "warn" : undefined}
            />
          </div>

          <div className="grid items-start gap-5 xl:grid-cols-[minmax(0,1fr)_380px]">
            <div className="flex flex-col gap-4">
              {/* Action bar */}
              <div className="flex flex-wrap items-center gap-3 rounded-2xl border border-line bg-panel px-5 py-4">
                <span className={`rounded px-2 py-0.5 text-[11px] font-semibold ${RUN_STATUS[run.status].cls}`}>{RUN_STATUS[run.status].label}</span>
                <span className="text-xs text-muted">
                  Lauf #{run.id} · erstellt {formatDate(run.createdAt, true)}
                  {run.message && ` · ${run.message}`}
                </span>
                <div className="ml-auto flex flex-wrap items-center gap-2">
                  <Btn onClick={() => void exportCsv(run)}>
                    <FileDown size={13} /> CSV-Bericht
                  </Btn>
                  {canRollback(run) && (
                    <Btn danger disabled={busy} onClick={() => setConfirm({ kind: "rollback", run })}>
                      <Undo2 size={13} /> Rückgängig machen
                    </Btn>
                  )}
                  {(run.status === "SIMULATED" || canResume(run)) && (
                    <button
                      type="button"
                      disabled={busy || (run.status === "SIMULATED" && (summary.stale || !!tooBig || run.copyFiles === 0))}
                      onClick={() => setConfirm({ kind: "copy", run })}
                      className="flex items-center gap-2 rounded-xl bg-forge px-5 py-2.5 text-sm font-semibold text-ink forge-glow transition-transform hover:scale-[1.02] disabled:cursor-not-allowed disabled:opacity-35 disabled:shadow-none"
                    >
                      {run.status === "SIMULATED" ? <Play size={16} /> : <RotateCcw size={16} />}
                      {run.status === "SIMULATED" ? "Kopieren starten" : run.status === "COMPLETED" ? "Fehler erneut versuchen" : "Fortsetzen"}
                    </button>
                  )}
                </div>
              </div>
              <ItemTable runId={run.id} executed={executed} reloadKey={reloadKey} />
            </div>

            <div className="flex flex-col gap-4">
              <section className="rounded-2xl border border-line bg-panel p-4">
                <div className="mb-3 text-[11px] tracking-wider text-dim uppercase">Nach Zielordner</div>
                {summary.byCategory.length === 0 ? (
                  <div className="text-xs text-dim">Nichts zu kopieren.</div>
                ) : (
                  <ul className="flex flex-col gap-1.5">
                    {summary.byCategory.map((c) => (
                      <li key={c.category} className="relative grid grid-cols-[minmax(0,1fr)_auto] items-center gap-3 overflow-hidden rounded-md px-2 py-1 text-xs">
                        <div className="absolute inset-y-0 left-0 rounded-md bg-forge/12" style={{ width: `${percent(c.bytes, maxCat)}%` }} />
                        <span className="relative truncate font-mono text-white">{c.category}</span>
                        <span className="relative font-mono text-muted">
                          {formatCount(c.files)} · {formatBytes(c.bytes)}
                        </span>
                      </li>
                    ))}
                  </ul>
                )}
              </section>

              <section className="rounded-2xl border border-line bg-panel p-4">
                <div className="mb-3 flex items-center gap-2 text-[11px] tracking-wider text-dim uppercase">
                  <History size={13} /> Verlauf
                </div>
                {runs.length === 0 ? (
                  <div className="text-xs text-dim">Noch keine Läufe.</div>
                ) : (
                  <ul className="flex flex-col gap-1.5">
                    {runs.map((r) => (
                      <li key={r.id}>
                        <div
                          role="button"
                          tabIndex={0}
                          onClick={() => setSelected(r.id)}
                          onKeyDown={(e) => e.key === "Enter" && setSelected(r.id)}
                          className={`flex cursor-pointer items-center gap-2 rounded-lg px-2.5 py-2 text-xs ${selected === r.id ? "bg-forge/10 ring-1 ring-forge/40" : "hover:bg-panel-hi"}`}
                        >
                          <span className={`shrink-0 rounded px-1.5 py-0.5 text-[10px] font-semibold ${RUN_STATUS[r.status].cls}`}>{RUN_STATUS[r.status].label}</span>
                          <div className="min-w-0 flex-1">
                            <div className="text-white">
                              #{r.id} · {formatDate(r.startedAt ?? r.createdAt, true)}
                            </div>
                            <div className="font-mono text-[10.5px] text-muted">
                              {r.status === "SIMULATED"
                                ? `${formatCount(r.copyFiles)} Dateien · ${formatBytes(r.copyBytes)}`
                                : `${formatCount(r.copiedFiles)}/${formatCount(r.copyFiles)} · ${formatBytes(r.bytesTransferred)}`}
                              {r.errorCount > 0 && <span className="text-bad"> · {formatCount(r.errorCount)} Fehler</span>}
                            </div>
                          </div>
                          {(r.status === "SIMULATED" || r.status === "ROLLED_BACK") && (
                            <button
                              type="button"
                              onClick={(e) => {
                                e.stopPropagation();
                                void removeRun(r);
                              }}
                              disabled={migrate.running}
                              className="rounded p-1 text-dim hover:bg-bad/10 hover:text-bad"
                              title="Aus dem Verlauf löschen"
                            >
                              <Trash2 size={12} />
                            </button>
                          )}
                        </div>
                      </li>
                    ))}
                  </ul>
                )}
                <p className="mt-3 flex items-start gap-1.5 text-[11px] leading-relaxed text-dim">
                  <Cloud size={12} className="mt-0.5 shrink-0" /> Dateien, die nur in der Cloud liegen (OneDrive „nur online“), werden nicht geöffnet und beim Kopieren übersprungen.
                </p>
              </section>
            </div>
          </div>
        </>
      )}

      {!summary && runs.length === 0 && target && (
        <div className="flex flex-col items-center gap-3 rounded-2xl border border-dashed border-line-hi px-6 py-16 text-center">
          <ClipboardList size={32} className="text-forge" />
          <div className="text-sm text-white">Noch kein Dry-Run</div>
          <div className="max-w-md text-xs text-muted">
            Am besten in dieser Reihenfolge: Quellen und Ziel scannen, Duplikate suchen, Dateien analysieren, Blueprint prüfen und dann hier den Dry-Run erstellen.
          </div>
        </div>
      )}

      {confirm && (
        <Confirm
          title={confirm.kind === "copy" ? `Lauf #${confirm.run.id} kopieren?` : `Lauf #${confirm.run.id} rückgängig machen?`}
          confirmLabel={confirm.kind === "copy" ? "Jetzt kopieren" : "Kopien entfernen"}
          danger={confirm.kind === "rollback"}
          onConfirm={() => void doConfirm()}
          onClose={() => setConfirm(null)}
        >
          {confirm.kind === "copy" ? (
            <>
              <p>
                {formatCount(confirm.run.copyFiles - confirm.run.copiedFiles)} Dateien ({formatBytes(confirm.run.copyBytes - confirm.run.bytesTransferred)}) werden nach{" "}
                <span className="font-mono text-cyan">{confirm.run.targetRoot}</span> kopiert{confirm.run.verify ? " und danach per SHA-256 geprüft" : ""}.
              </p>
              <p className="mt-2">Die Quellen bleiben unverändert. Vorhandene Dateien im Ziel werden nie überschrieben. Du kannst jederzeit pausieren, abbrechen und später fortsetzen.</p>
            </>
          ) : (
            <>
              <p>Alle Dateien und leeren Ordner, die dieser Lauf im Ziel angelegt hat, werden gelöscht.</p>
              <p className="mt-2">
                Dateien, die du seitdem verändert hast, bleiben stehen. Quellen werden nicht angefasst, und Dateien, die schon vorher im Ziel lagen, auch nicht.
              </p>
            </>
          )}
        </Confirm>
      )}
    </div>
  );
}
