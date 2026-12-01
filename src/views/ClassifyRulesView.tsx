import {
  AlertTriangle,
  ArrowDown,
  ArrowRight,
  ArrowUp,
  Bot,
  CheckCircle2,
  ChevronDown,
  Cloud,
  FileText,
  FolderOpen,
  FolderTree,
  Image as ImageIcon,
  Loader2,
  Pause,
  Play,
  Plus,
  RefreshCw,
  RotateCcw,
  Save,
  ScanLine,
  ScanText,
  ShieldCheck,
  Sparkles,
  Square,
  Tags,
  Trash2,
  Undo2,
} from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import type { ClassifyController } from "../hooks/useClassify";
import { api, errorMessage } from "../lib/api";
import { formatBytes, formatCount, formatDate, formatDuration, percent } from "../lib/format";
import type {
  Blueprint,
  BlueprintDefaults,
  BlueprintPreview,
  CategoryRule,
  ClassifierSettings,
  ClassifyFinished,
  ClassifySummary,
  CountBytes,
  MediaType,
  Placeholder,
  RouteRule,
  SampleTarget,
} from "../lib/types";

interface Props {
  classify: ClassifyController;
  scanVersion: number;
  dedupeVersion: number;
  /** A scan or duplicate search is running (they share the disk lock). */
  otherJobRunning: boolean;
  onGoToScan: () => void;
}

const PREVIEW_DEBOUNCE_MS = 450;
const FIXED_CATEGORIES = ["TABELLE", "SONSTIGES"];

const MEDIA: { id: MediaType; label: string }[] = [
  { id: "IMAGE", label: "Bilder" },
  { id: "DOCUMENT", label: "Dokumente" },
  { id: "VIDEO", label: "Videos" },
  { id: "AUDIO", label: "Musik" },
  { id: "APP", label: "Apps" },
  { id: "ARCHIVE", label: "Archive" },
  { id: "OTHER", label: "Sonstige" },
];

const ORIENTATION_LABEL: Record<string, string> = {
  PORTRAIT: "Hochformat",
  LANDSCAPE: "Querformat",
  SQUARE: "Quadratisch",
  "–": "Unbekannt",
};

const SOURCE_LABEL: Record<string, string> = {
  RULES: "Stichwörter",
  OCR: "OCR + Stichwörter",
  OLLAMA: "Ollama",
  FILENAME: "nur Dateiname",
  EXTENSION: "Dateiendung",
  EXIF: "EXIF",
  HEADER: "Bild-Header",
};

const mediaLabel = (key: string) => MEDIA.find((m) => m.id === key)?.label ?? key;
const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);

// ---------------------------------------------------------------------------
// Small building blocks
// ---------------------------------------------------------------------------

function Card({ title, icon, actions, children, className = "" }: { title: string; icon: ReactNode; actions?: ReactNode; children: ReactNode; className?: string }) {
  return (
    <section className={`rounded-2xl border border-line bg-panel ${className}`}>
      <header className="flex flex-wrap items-center gap-3 border-b border-line px-5 py-3">
        <span className="text-forge">{icon}</span>
        <h2 className="text-sm font-semibold text-white">{title}</h2>
        <div className="ml-auto flex flex-wrap items-center gap-2">{actions}</div>
      </header>
      <div className="p-5">{children}</div>
    </section>
  );
}

function Toggle({ on, onChange, disabled, label }: { on: boolean; onChange: (v: boolean) => void; disabled?: boolean; label: string }) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={on}
      aria-label={label}
      disabled={disabled}
      onClick={() => onChange(!on)}
      className={`relative h-5 w-9 shrink-0 rounded-full transition-colors disabled:cursor-not-allowed disabled:opacity-40 ${on ? "bg-forge" : "bg-line-hi"}`}
    >
      <span className={`absolute top-0.5 h-4 w-4 rounded-full bg-white transition-[left] ${on ? "left-[18px]" : "left-0.5"}`} />
    </button>
  );
}

function Btn({
  children,
  onClick,
  disabled,
  primary,
  danger,
  title,
}: {
  children: ReactNode;
  onClick: () => void;
  disabled?: boolean;
  primary?: boolean;
  danger?: boolean;
  title?: string;
}) {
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

const inputCls =
  "w-full rounded-lg border border-line-hi bg-ink px-2.5 py-1.5 text-xs text-white placeholder:text-dim focus:border-forge/60 focus:outline-none";

// ---------------------------------------------------------------------------
// Run panel + KPIs
// ---------------------------------------------------------------------------

function LastRun({ run }: { run: ClassifyFinished }) {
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
            <Square size={12} /> Abgebrochen – Ergebnisse bis dahin sind gespeichert
          </span>
        ) : (
          <span className="flex items-center gap-1 text-ok">
            <CheckCircle2 size={12} /> Letzte Analyse {formatDate(run.finishedAt, true)}
          </span>
        )}
        <span className="font-mono">
          {formatCount(run.classified)} Dateien · {formatCount(run.images)} Bilder · {formatCount(run.documents)} Dokumente · {formatDuration(run.durationMs)}
        </span>
        {run.ocrUsed > 0 && <span className="font-mono">{formatCount(run.ocrUsed)} × OCR</span>}
        {run.ollamaUsed > 0 && <span className="font-mono">{formatCount(run.ollamaUsed)} × Ollama</span>}
        {run.cloudSkipped > 0 && (
          <span className="flex items-center gap-1" title="Nur online gespeicherte Dateien werden nicht geöffnet, damit kein Download startet. Sie werden nach Endung und Dateiname eingeordnet.">
            <Cloud size={12} /> {formatCount(run.cloudSkipped)} nur in der Cloud (nach Name eingeordnet)
          </span>
        )}
        {run.errorCount > 0 && (
          <button type="button" onClick={() => setOpen((o) => !o)} className="flex items-center gap-1 text-warn hover:underline">
            <AlertTriangle size={12} /> {formatCount(run.errorCount)} Hinweise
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
  classify,
  summary,
  otherJobRunning,
  onError,
}: {
  classify: ClassifyController;
  summary: ClassifySummary | null;
  otherJobRunning: boolean;
  onError: (m: string | null) => void;
}) {
  const p = classify.progress;
  const lastRun = classify.finished ?? summary?.lastRun ?? null;
  const pending = summary?.pending ?? 0;
  const pct = p && p.filesTotal > 0 ? (p.filesDone / p.filesTotal) * 100 : null;

  async function run(action: () => Promise<void>) {
    onError(null);
    try {
      await action();
    } catch (err) {
      onError(errorMessage(err));
    }
  }

  return (
    <div className="rounded-2xl border border-line bg-panel p-5">
      <div className="flex flex-wrap items-center gap-x-6 gap-y-3">
        <div className="flex min-w-0 flex-1 flex-col gap-2">
          {classify.running ? (
            <div className="flex flex-col gap-1.5 text-sm">
              <div className="flex flex-wrap items-center gap-2 text-white">
                {classify.paused ? <Pause size={16} className="text-warn" /> : <Loader2 size={16} className="animate-spin text-forge" />}
                {classify.paused ? "Pausiert" : "Analysiere Bilder und Dokumente …"}
                {p && p.filesTotal > 0 && (
                  <span className="font-mono text-xs text-dim">
                    {formatCount(p.filesDone)} / {formatCount(p.filesTotal)} Dateien · {formatCount(p.images)} Bilder · {formatCount(p.documents)} Dokumente
                    {p.ocrUsed > 0 && ` · ${formatCount(p.ocrUsed)} OCR`}
                    {p.ollamaUsed > 0 && ` · ${formatCount(p.ollamaUsed)} Ollama`}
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
                {p?.etaMs != null && <span className="shrink-0">noch ca. {formatDuration(p.etaMs)}</span>}
                {p && p.errors > 0 && <span className="shrink-0 text-warn">{formatCount(p.errors)} Hinweise</span>}
              </div>
            </div>
          ) : (
            <div className="flex flex-col gap-1">
              <div className="flex items-center gap-2 text-sm text-white">
                <ShieldCheck size={16} className="text-ok" />
                Nur lesen: Bilder werden über Header und EXIF erkannt, Dokumente über die ersten 2.000 Zeichen Text.
              </div>
              {summary && summary.uniqueFiles > 0 && (
                <div className="text-xs text-muted">
                  {pending > 0
                    ? `${formatCount(pending)} von ${formatCount(summary.uniqueFiles)} eindeutigen Dateien sind noch nicht analysiert. Duplikate werden übersprungen, sie werden nicht kopiert.`
                    : `Alle ${formatCount(summary.uniqueFiles)} eindeutigen Dateien sind analysiert. Neue oder geänderte Dateien kommen nach dem nächsten Scan dazu.`}
                </div>
              )}
              {lastRun && <LastRun run={lastRun} />}
            </div>
          )}
        </div>
        <div className="flex items-center gap-2">
          {!classify.running ? (
            <button
              type="button"
              disabled={!summary || summary.uniqueFiles === 0 || otherJobRunning || pending === 0}
              onClick={() => void run(classify.start)}
              title={otherJobRunning ? "Erst wenn Scan bzw. Duplikatsuche fertig ist" : pending === 0 ? "Nichts zu tun" : undefined}
              className="flex items-center gap-2 rounded-xl bg-forge px-5 py-2.5 text-sm font-semibold text-ink forge-glow transition-transform hover:scale-[1.02] disabled:cursor-not-allowed disabled:opacity-35 disabled:shadow-none"
            >
              <Play size={16} /> {summary && summary.classified > 0 ? "Neue Dateien analysieren" : "Dateien analysieren"}
            </button>
          ) : (
            <>
              {classify.paused ? (
                <button type="button" onClick={() => void run(classify.resume)} className="flex items-center gap-2 rounded-xl bg-forge px-4 py-2.5 text-sm font-semibold text-ink">
                  <Play size={16} /> Fortsetzen
                </button>
              ) : (
                <button
                  type="button"
                  onClick={() => void run(classify.pause)}
                  className="flex items-center gap-2 rounded-xl border border-line-hi px-4 py-2.5 text-sm text-white hover:bg-panel-hi"
                >
                  <Pause size={16} /> Pause
                </button>
              )}
              <button
                type="button"
                onClick={() => void run(classify.cancel)}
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

function Breakdown({ title, icon, rows, label, empty }: { title: string; icon: ReactNode; rows: CountBytes[]; label: (k: string) => string; empty: string }) {
  const total = rows.reduce((s, r) => s + r.files, 0);
  return (
    <div className="rounded-2xl border border-line bg-panel p-4">
      <div className="mb-3 flex items-center gap-2 text-[11px] tracking-wider text-dim uppercase">
        {icon}
        {title}
        {total > 0 && <span className="ml-auto font-mono normal-case tracking-normal text-muted">{formatCount(total)}</span>}
      </div>
      {rows.length === 0 ? (
        <div className="text-xs text-dim">{empty}</div>
      ) : (
        <ul className="flex flex-col gap-1.5">
          {rows.slice(0, 7).map((r) => (
            <li key={r.key} className="grid grid-cols-[minmax(0,1fr)_auto] items-center gap-x-3 text-xs">
              <span className="truncate text-white">{label(r.key)}</span>
              <span className="font-mono text-muted">
                {formatCount(r.files)} · {formatBytes(r.bytes)}
              </span>
              <div className="col-span-2 h-1 overflow-hidden rounded-full bg-line">
                <div className="h-full rounded-full bg-cyan/70" style={{ width: `${percent(r.files, total)}%` }} />
              </div>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

// ---------------------------------------------------------------------------
// Blueprint editor
// ---------------------------------------------------------------------------

type FocusTarget = { el: HTMLInputElement; apply: (value: string) => void };

function useTemplateExample(template: string, fileId: number | null) {
  const [example, setExample] = useState<{ source: string; rendered: string } | null>(null);
  useEffect(() => {
    if (!template.trim()) {
      setExample(null);
      return;
    }
    let alive = true;
    const t = window.setTimeout(() => {
      api
        .renderTemplate(template, fileId)
        .then((r) => alive && setExample({ source: r.sourcePath, rendered: r.rendered }))
        .catch(() => alive && setExample(null));
    }, 250);
    return () => {
      alive = false;
      window.clearTimeout(t);
    };
  }, [template, fileId]);
  return example;
}

function RuleCard({
  rule,
  index,
  count,
  categories,
  sampleFileId,
  stats,
  onChange,
  onMove,
  onRemove,
  onFocusField,
}: {
  rule: RouteRule;
  index: number;
  count: number;
  categories: CategoryRule[];
  sampleFileId: number | null;
  stats: { files: number; bytes: number } | undefined;
  onChange: (r: RouteRule) => void;
  onMove: (delta: number) => void;
  onRemove: () => void;
  onFocusField: (f: FocusTarget) => void;
}) {
  const example = useTemplateExample(rule.rename, sampleFileId);
  const [extText, setExtText] = useState(rule.extensions.join(", "));
  useEffect(() => {
    // Keep the text in sync when the rule is replaced from outside (reset, discard).
    setExtText((t) => (same(parseList(t), rule.extensions) ? t : rule.extensions.join(", ")));
  }, [rule.extensions]);

  const toggleMedia = (m: MediaType) =>
    onChange({ ...rule, mediaTypes: rule.mediaTypes.includes(m) ? rule.mediaTypes.filter((x) => x !== m) : [...rule.mediaTypes, m] });
  const toggleCategory = (c: string) =>
    onChange({ ...rule, docCategories: rule.docCategories.includes(c) ? rule.docCategories.filter((x) => x !== c) : [...rule.docCategories, c] });
  const showCategories = rule.mediaTypes.length === 0 || rule.mediaTypes.includes("DOCUMENT");

  const field = (key: "folder" | "rename") => ({
    value: rule[key],
    onChange: (e: React.ChangeEvent<HTMLInputElement>) => onChange({ ...rule, [key]: e.target.value }),
    onFocus: (e: React.FocusEvent<HTMLInputElement>) => onFocusField({ el: e.currentTarget, apply: (v) => onChange({ ...rule, [key]: v }) }),
  });

  return (
    <li className={`rounded-xl border bg-ink/60 p-3.5 ${rule.enabled ? "border-line-hi" : "border-line opacity-60"}`}>
      <div className="flex items-center gap-2">
        <span className="w-5 text-center font-mono text-[11px] text-dim">{index + 1}</span>
        <Toggle on={rule.enabled} onChange={(enabled) => onChange({ ...rule, enabled })} label="Regel aktiv" />
        <input
          value={rule.label}
          onChange={(e) => onChange({ ...rule, label: e.target.value })}
          className="min-w-0 flex-1 bg-transparent text-sm font-semibold text-white focus:outline-none"
          aria-label="Name der Regel"
        />
        {stats && (
          <span className="shrink-0 font-mono text-[11px] text-muted" title="Dateien, die diese Regel nach aktuellem Stand trifft">
            {formatCount(stats.files)} · {formatBytes(stats.bytes)}
          </span>
        )}
        <button type="button" disabled={index === 0} onClick={() => onMove(-1)} className="rounded p-1 text-muted hover:bg-panel-hi hover:text-white disabled:opacity-25" title="Nach oben (höhere Priorität)">
          <ArrowUp size={14} />
        </button>
        <button type="button" disabled={index === count - 1} onClick={() => onMove(1)} className="rounded p-1 text-muted hover:bg-panel-hi hover:text-white disabled:opacity-25" title="Nach unten">
          <ArrowDown size={14} />
        </button>
        <button type="button" onClick={onRemove} className="rounded p-1 text-muted hover:bg-bad/10 hover:text-bad" title="Regel löschen">
          <Trash2 size={14} />
        </button>
      </div>

      <div className="mt-3 grid grid-cols-[88px_minmax(0,1fr)] items-center gap-x-3 gap-y-2 text-xs">
        <span className="text-dim">Wenn</span>
        <div className="flex flex-wrap gap-1">
          {MEDIA.map((m) => {
            const on = rule.mediaTypes.includes(m.id);
            return (
              <button
                key={m.id}
                type="button"
                onClick={() => toggleMedia(m.id)}
                className={`rounded-full border px-2 py-0.5 text-[11px] ${on ? "border-forge/50 bg-forge/15 text-forge" : "border-line-hi text-muted hover:text-white"}`}
              >
                {m.label}
              </button>
            );
          })}
          {rule.mediaTypes.length === 0 && <span className="self-center text-[11px] text-dim">(alle Dateiarten)</span>}
        </div>

        {showCategories && (
          <>
            <span className="text-dim">Kategorie</span>
            <div className="flex flex-wrap gap-1">
              {categories.map((c) => {
                const on = rule.docCategories.includes(c.id);
                return (
                  <button
                    key={c.id}
                    type="button"
                    onClick={() => toggleCategory(c.id)}
                    className={`rounded-full border px-2 py-0.5 text-[11px] ${on ? "border-cyan/50 bg-cyan/10 text-cyan" : "border-line-hi text-muted hover:text-white"}`}
                  >
                    {c.folder}
                  </button>
                );
              })}
              {rule.docCategories.length === 0 && <span className="self-center text-[11px] text-dim">(alle)</span>}
            </div>
          </>
        )}

        <span className="text-dim">Endungen</span>
        <input
          value={extText}
          onChange={(e) => {
            setExtText(e.target.value);
            onChange({ ...rule, extensions: parseList(e.target.value).map((x) => x.replace(/^\./, "").toLowerCase()) });
          }}
          placeholder="leer = alle, z. B. jpg, png"
          className={`${inputCls} font-mono`}
        />

        <span className="text-dim">Zielordner</span>
        <div className="flex items-center gap-1.5">
          <FolderOpen size={13} className="shrink-0 text-forge" />
          <input {...field("folder")} className={`${inputCls} font-mono`} placeholder="z. B. 01_Bilder/{orientation}/{year}" />
        </div>

        <span className="text-dim">Umbenennen</span>
        <input {...field("rename")} className={`${inputCls} font-mono`} placeholder="leer = Originalname behalten" />

        {example && (
          <>
            <span />
            <div className="flex min-w-0 items-center gap-1.5 font-mono text-[11px]">
              <span className="truncate text-muted" title={example.source}>
                {example.source.split(/[\\/]/).pop()}
              </span>
              <ArrowRight size={11} className="shrink-0 text-forge" />
              <span className="truncate text-ok" title={example.rendered}>
                {example.rendered}
              </span>
            </div>
          </>
        )}
      </div>
    </li>
  );
}

function parseList(text: string): string[] {
  return text
    .split(/[,;\n]/)
    .map((s) => s.trim())
    .filter(Boolean);
}

function PlaceholderBar({ placeholders, onInsert }: { placeholders: Placeholder[]; onInsert: (token: string) => void }) {
  return (
    <div className="flex flex-wrap items-center gap-1">
      <span className="mr-1 text-[11px] text-dim">Platzhalter einfügen:</span>
      {placeholders.map((p) => (
        <button
          key={p.token}
          type="button"
          // Keep focus in the template field so the token lands at the cursor.
          onMouseDown={(e) => e.preventDefault()}
          onClick={() => onInsert(p.token)}
          title={p.description}
          className="rounded border border-line-hi bg-ink px-1.5 py-0.5 font-mono text-[10.5px] text-cyan hover:border-cyan/50"
        >
          {p.token}
        </button>
      ))}
    </div>
  );
}

// ---------------------------------------------------------------------------
// Live preview
// ---------------------------------------------------------------------------

type FolderPreviewRow = BlueprintPreview["folders"][number];

function FolderRow({ name, files, bytes, max, depth }: { name: string; files: number; bytes: number; max: number; depth: number }) {
  return (
    <div className="relative grid grid-cols-[minmax(0,1fr)_auto] items-center gap-3 overflow-hidden rounded-md px-2 py-1 text-xs">
      <div className={`absolute inset-y-0 left-0 rounded-md ${depth === 0 ? "bg-forge/12" : "bg-cyan/8"}`} style={{ width: `${percent(bytes, max)}%` }} />
      <span className="relative flex min-w-0 items-center gap-1.5 font-mono text-white" style={{ paddingLeft: depth * 16 }}>
        <FolderOpen size={12} className={depth === 0 ? "shrink-0 text-forge" : "shrink-0 text-cyan"} />
        <span className="truncate">{name}</span>
      </span>
      <span className="relative font-mono text-muted">
        {formatCount(files)} · {formatBytes(bytes)}
      </span>
    </div>
  );
}

function PreviewPanel({
  preview,
  loading,
  error,
  rules,
}: {
  preview: BlueprintPreview | null;
  loading: boolean;
  error: string | null;
  rules: RouteRule[];
}) {
  // Group "01_Bilder\\Querformat" under "01_Bilder"; tops and children by size.
  const tree = useMemo(() => {
    const tops = new Map<string, { name: string; files: number; bytes: number; children: FolderPreviewRow[] }>();
    for (const f of preview?.folders ?? []) {
      const name = f.folder.split("\\")[0];
      const t = tops.get(name) ?? { name, files: 0, bytes: 0, children: [] };
      t.files += f.files;
      t.bytes += f.bytes;
      if (f.folder !== name) t.children.push(f);
      tops.set(name, t);
    }
    const list = [...tops.values()].sort((a, b) => b.bytes - a.bytes);
    list.forEach((t) => t.children.sort((a, b) => b.bytes - a.bytes));
    return list;
  }, [preview]);
  const maxBytes = Math.max(1, ...tree.map((t) => t.bytes));
  const byRule = useMemo(() => {
    const m = new Map<string, SampleTarget[]>();
    for (const s of preview?.samples ?? []) {
      const k = s.ruleId ?? "__fallback";
      m.set(k, [...(m.get(k) ?? []), s]);
    }
    return m;
  }, [preview]);
  const ruleLabel = (id: string) => (id === "__fallback" ? "Nicht zugeordnet" : (rules.find((r) => r.id === id)?.label ?? id));

  return (
    <Card
      title="Live-Vorschau der Zielstruktur"
      icon={<FolderTree size={16} />}
      actions={loading ? <Loader2 size={14} className="animate-spin text-muted" /> : null}
      className="lg:sticky lg:top-4"
    >
      {error ? (
        <div className="flex items-start gap-2 rounded-lg border border-bad/30 bg-bad/10 p-3 text-xs text-bad">
          <AlertTriangle size={14} className="mt-0.5 shrink-0" /> {error}
        </div>
      ) : !preview ? (
        <div className="text-xs text-dim">Berechne …</div>
      ) : preview.totalFiles === 0 ? (
        <div className="text-xs text-dim">Noch keine Dateien im Index. Bitte zuerst scannen.</div>
      ) : (
        <div className="flex flex-col gap-4">
          <div className="text-xs text-muted">
            <span className="font-mono text-white">{formatCount(preview.totalFiles)}</span> eindeutige Dateien ·{" "}
            <span className="font-mono text-white">{formatBytes(preview.totalBytes)}</span> landen im Ziel. Nichts wird kopiert, das passiert erst in „Vorschau &amp; Start“.
            {preview.unclassified > 0 && (
              <div className="mt-1 flex items-center gap-1 text-warn">
                <AlertTriangle size={12} /> {formatCount(preview.unclassified)} Dateien sind noch nicht analysiert; Bilder ohne Ausrichtung landen vorerst unter „Unbekannt“.
              </div>
            )}
          </div>

          <ul className="flex max-h-[340px] flex-col gap-0.5 overflow-y-auto pr-1">
            {tree.map((top) => (
              <li key={top.name}>
                <FolderRow name={top.name} files={top.files} bytes={top.bytes} max={maxBytes} depth={0} />
                {top.children.length > 0 && (
                  <ul className="flex flex-col gap-0.5">
                    {top.children.map((c) => (
                      <li key={c.folder}>
                        <FolderRow name={c.folder.slice(top.name.length + 1)} files={c.files} bytes={c.bytes} max={maxBytes} depth={1} />
                      </li>
                    ))}
                  </ul>
                )}
              </li>
            ))}
          </ul>

          <div>
            <div className="mb-2 text-[11px] tracking-wider text-dim uppercase">Beispiele</div>
            <div className="flex max-h-[320px] flex-col gap-2.5 overflow-y-auto pr-1">
              {[...byRule.entries()].map(([id, samples]) => (
                <div key={id}>
                  <div className="mb-1 text-[11px] font-semibold text-muted">{ruleLabel(id)}</div>
                  <ul className="flex flex-col gap-1">
                    {samples.map((s) => (
                      <li key={s.fileId} className="rounded-md bg-ink/70 px-2 py-1 font-mono text-[11px]">
                        <div className="truncate text-dim" title={s.sourcePath}>
                          {s.sourcePath}
                        </div>
                        <div className="flex min-w-0 items-center gap-1">
                          <ArrowRight size={11} className="shrink-0 text-forge" />
                          <span className="truncate text-white" title={s.targetPath}>
                            {s.targetPath}
                          </span>
                          {s.renamed && <span className="shrink-0 rounded bg-cyan/15 px-1 text-[9.5px] text-cyan">umbenannt</span>}
                        </div>
                      </li>
                    ))}
                  </ul>
                </div>
              ))}
            </div>
          </div>
        </div>
      )}
    </Card>
  );
}

// ---------------------------------------------------------------------------
// Document categories + OCR / Ollama
// ---------------------------------------------------------------------------

function CategoryEditor({ categories, onChange }: { categories: CategoryRule[]; onChange: (c: CategoryRule[]) => void }) {
  const [texts, setTexts] = useState<Record<string, string>>({});
  useEffect(() => {
    setTexts((prev) => {
      const next: Record<string, string> = {};
      for (const c of categories) {
        const old = prev[c.id];
        next[c.id] = old !== undefined && same(parseList(old), c.keywords) ? old : c.keywords.join(", ");
      }
      return next;
    });
  }, [categories]);

  const update = (i: number, patch: Partial<CategoryRule>) => onChange(categories.map((c, j) => (j === i ? { ...c, ...patch } : c)));

  function add() {
    let n = 1;
    while (categories.some((c) => c.id === `NEU_${n}`)) n++;
    // Insert before the two fixed categories so it is matched like the others.
    const fixedAt = categories.findIndex((c) => FIXED_CATEGORIES.includes(c.id));
    const fresh = { id: `NEU_${n}`, folder: `Neue_Kategorie_${n}`, keywords: [] };
    const next = [...categories];
    next.splice(fixedAt < 0 ? next.length : fixedAt, 0, fresh);
    onChange(next);
  }

  return (
    <div className="flex flex-col gap-2">
      <div className="grid grid-cols-[minmax(130px,180px)_minmax(0,1fr)_28px] gap-2 px-1 text-[11px] tracking-wider text-dim uppercase">
        <span>Ordner</span>
        <span>Stichwörter (Komma-getrennt, /regex/ möglich)</span>
        <span />
      </div>
      {categories.map((c, i) => {
        const fixed = FIXED_CATEGORIES.includes(c.id);
        return (
          <div key={c.id} className="grid grid-cols-[minmax(130px,180px)_minmax(0,1fr)_28px] items-start gap-2">
            <div className="flex flex-col gap-0.5">
              <input value={c.folder} onChange={(e) => update(i, { folder: e.target.value })} className={`${inputCls} font-mono`} aria-label="Ordnername" />
              <span className="px-1 font-mono text-[10px] text-dim">{c.id}</span>
            </div>
            {fixed ? (
              <div className="rounded-lg border border-dashed border-line-hi px-2.5 py-1.5 text-[11px] text-dim">
                {c.id === "TABELLE" ? "Automatisch für .xlsx, .xls, .xlsm, .ods, .csv" : "Alles, wozu kein Stichwort passt"}
              </div>
            ) : (
              <textarea
                value={texts[c.id] ?? c.keywords.join(", ")}
                onChange={(e) => {
                  setTexts((t) => ({ ...t, [c.id]: e.target.value }));
                  update(i, { keywords: parseList(e.target.value) });
                }}
                rows={2}
                className={`${inputCls} resize-y leading-relaxed`}
              />
            )}
            <button
              type="button"
              disabled={fixed}
              onClick={() => onChange(categories.filter((_, j) => j !== i))}
              className="mt-1 rounded p-1 text-muted hover:bg-bad/10 hover:text-bad disabled:invisible"
              title="Kategorie löschen"
            >
              <Trash2 size={14} />
            </button>
          </div>
        );
      })}
      <div>
        <Btn onClick={add}>
          <Plus size={13} /> Kategorie hinzufügen
        </Btn>
      </div>
      <p className="text-[11px] leading-relaxed text-dim">
        Ganze Wörter, Groß-/Kleinschreibung egal. Treffer im Dateinamen zählen doppelt. Bei Gleichstand gewinnt die obere Kategorie. Absender (Firmenname mit GmbH, AG, …) und
        Dokumentdatum werden zusätzlich erkannt und stehen als {"{sender}"} und {"{year}"} zur Verfügung.
      </p>
    </div>
  );
}

function EnginePanel({
  settings,
  ocrAvailable,
  onChange,
}: {
  settings: ClassifierSettings;
  ocrAvailable: boolean;
  onChange: (s: ClassifierSettings) => void;
}) {
  const [models, setModels] = useState<string[] | null>(null);
  const [modelError, setModelError] = useState<string | null>(null);
  const [loadingModels, setLoadingModels] = useState(false);
  const o = settings.ollama;
  const setOllama = (patch: Partial<typeof o>) => onChange({ ...settings, ollama: { ...o, ...patch } });

  const loadModels = useCallback(async (url: string) => {
    setLoadingModels(true);
    setModelError(null);
    try {
      setModels(await api.ollamaModels(url));
    } catch (err) {
      setModels(null);
      setModelError(errorMessage(err));
    } finally {
      setLoadingModels(false);
    }
  }, []);

  useEffect(() => {
    if (o.enabled && models === null && !modelError) void loadModels(o.url);
  }, [o.enabled, o.url, models, modelError, loadModels]);

  const modelOptions = models && !models.includes(o.model) && o.model ? [o.model, ...models] : (models ?? [o.model]);

  return (
    <div className="flex flex-col gap-4">
      <div className="flex items-start gap-3">
        <Toggle on={settings.ocrEnabled && ocrAvailable} disabled={!ocrAvailable} onChange={(ocrEnabled) => onChange({ ...settings, ocrEnabled })} label="Windows-OCR" />
        <div className="text-xs">
          <div className="flex items-center gap-1.5 font-semibold text-white">
            <ScanText size={14} className="text-cyan" /> Windows-OCR für gescannte PDFs
          </div>
          <div className="mt-0.5 leading-relaxed text-muted">
            {ocrAvailable
              ? "PDFs ohne Textebene: die erste Seite wird offline mit Windows.Media.Ocr gelesen. Langsamer, aber nichts verlässt den Rechner."
              : "Nicht verfügbar: benötigt Windows 10/11 mit installiertem OCR-Sprachpaket (Einstellungen → Zeit und Sprache → Sprache)."}
          </div>
        </div>
      </div>

      <div className="flex items-start gap-3">
        <Toggle on={o.enabled} onChange={(enabled) => setOllama({ enabled })} label="Ollama verwenden" />
        <div className="flex min-w-0 flex-1 flex-col gap-2 text-xs">
          <div>
            <div className="flex items-center gap-1.5 font-semibold text-white">
              <Bot size={14} className="text-cyan" /> Lokales Sprachmodell (Ollama)
            </div>
            <div className="mt-0.5 leading-relaxed text-muted">
              Schickt den Textausschnitt an Ollama auf diesem Rechner und bekommt Kategorie, Absender, Datum und einen Dateinamen-Vorschlag ({"{suggested_name}"}). Fällt Ollama aus, greifen die
              Stichwörter. Deutlich langsamer als die Stichwort-Regeln.
            </div>
          </div>
          {o.enabled && (
            <div className="grid grid-cols-[64px_minmax(0,1fr)] items-center gap-x-3 gap-y-2">
              <span className="text-dim">Adresse</span>
              <input
                value={o.url}
                onChange={(e) => {
                  setOllama({ url: e.target.value });
                  setModels(null);
                  setModelError(null);
                }}
                className={`${inputCls} font-mono`}
              />
              <span className="text-dim">Modell</span>
              <div className="flex items-center gap-2">
                <select value={o.model} onChange={(e) => setOllama({ model: e.target.value })} className={`${inputCls} font-mono`}>
                  {modelOptions.map((m) => (
                    <option key={m} value={m}>
                      {m}
                    </option>
                  ))}
                </select>
                <button type="button" onClick={() => void loadModels(o.url)} className="rounded p-1.5 text-muted hover:bg-panel-hi hover:text-white" title="Modelle neu laden">
                  <RefreshCw size={13} className={loadingModels ? "animate-spin" : ""} />
                </button>
              </div>
              {modelError && (
                <>
                  <span />
                  <span className="flex items-center gap-1 text-warn">
                    <AlertTriangle size={12} /> {modelError}
                  </span>
                </>
              )}
              {models && models.length === 0 && (
                <>
                  <span />
                  <span className="text-warn">Keine Modelle installiert. Zum Beispiel: ollama pull llama3.2</span>
                </>
              )}
            </div>
          )}
        </div>
      </div>
    </div>
  );
}

// ---------------------------------------------------------------------------
// View
// ---------------------------------------------------------------------------

export default function ClassifyRulesView({ classify, scanVersion, dedupeVersion, otherJobRunning, onGoToScan }: Props) {
  const [defaults, setDefaults] = useState<BlueprintDefaults | null>(null);
  const [summary, setSummary] = useState<ClassifySummary | null>(null);
  const [savedBp, setSavedBp] = useState<Blueprint | null>(null);
  const [bp, setBp] = useState<Blueprint | null>(null);
  const [savedSettings, setSavedSettings] = useState<ClassifierSettings | null>(null);
  const [settings, setSettings] = useState<ClassifierSettings | null>(null);
  const [preview, setPreview] = useState<BlueprintPreview | null>(null);
  const [previewLoading, setPreviewLoading] = useState(false);
  const [previewError, setPreviewError] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<{ text: string; reclassify: boolean } | null>(null);
  const [saving, setSaving] = useState(false);
  const focus = useRef<FocusTarget | null>(null);

  const loadSummary = useCallback(() => {
    api.classifySummary().then(setSummary).catch((e) => setError(errorMessage(e)));
  }, []);

  useEffect(() => {
    Promise.all([api.blueprintDefaults(), api.blueprint(), api.classifierSettings()])
      .then(([d, b, s]) => {
        setDefaults(d);
        setSavedBp(b);
        setBp(b);
        setSavedSettings(s);
        setSettings(s);
      })
      .catch((e) => setError(errorMessage(e)));
  }, []);

  useEffect(loadSummary, [loadSummary, scanVersion, dedupeVersion, classify.version]);

  // Live preview of the unsaved draft, debounced while typing.
  useEffect(() => {
    if (!bp) return;
    let alive = true;
    setPreviewLoading(true);
    const t = window.setTimeout(() => {
      api
        .previewBlueprint(bp)
        .then((p) => {
          if (!alive) return;
          setPreview(p);
          setPreviewError(null);
        })
        .catch((e) => alive && setPreviewError(errorMessage(e)))
        .finally(() => alive && setPreviewLoading(false));
    }, PREVIEW_DEBOUNCE_MS);
    return () => {
      alive = false;
      window.clearTimeout(t);
    };
    // savedSettings: category folder names change the preview.
  }, [bp, savedSettings, scanVersion, dedupeVersion, classify.version]);

  const bpDirty = !!bp && !!savedBp && !same(bp, savedBp);
  const settingsDirty = !!settings && !!savedSettings && !same(settings, savedSettings);
  const locked = classify.running;

  // Files per rule, summed over its fixed top-level folder in the preview.
  const ruleStats = useMemo(() => {
    const m = new Map<string, { files: number; bytes: number }>();
    if (!preview || !bp) return m;
    for (const r of bp.rules) {
      const head = r.folder.split(/[\\/]/)[0];
      if (!head || head.includes("{")) continue;
      let files = 0;
      let bytes = 0;
      for (const f of preview.folders) {
        if (f.folder === head || f.folder.startsWith(`${head}\\`)) {
          files += f.files;
          bytes += f.bytes;
        }
      }
      // Only meaningful when no other rule shares the top folder.
      if (bp.rules.filter((o) => o.enabled && o.folder.split(/[\\/]/)[0] === head).length === 1) m.set(r.id, { files, bytes });
    }
    return m;
  }, [preview, bp]);

  const sampleFor = (ruleId: string) => preview?.samples.find((s) => s.ruleId === ruleId)?.fileId ?? null;

  function insertPlaceholder(token: string) {
    const f = focus.current;
    if (!f || !document.body.contains(f.el)) return;
    const el = f.el;
    const start = el.selectionStart ?? el.value.length;
    const end = el.selectionEnd ?? start;
    const value = el.value.slice(0, start) + token + el.value.slice(end);
    f.apply(value);
    requestAnimationFrame(() => {
      el.focus();
      el.setSelectionRange(start + token.length, start + token.length);
    });
  }

  const updateRule = (i: number, r: RouteRule) => bp && setBp({ ...bp, rules: bp.rules.map((x, j) => (j === i ? r : x)) });
  const moveRule = (i: number, d: number) => {
    if (!bp) return;
    const rules = [...bp.rules];
    const [r] = rules.splice(i, 1);
    rules.splice(i + d, 0, r);
    setBp({ ...bp, rules });
  };
  const addRule = () =>
    bp &&
    setBp({
      ...bp,
      rules: [
        ...bp.rules,
        {
          id: `regel-${Date.now().toString(36)}`,
          label: "Neue Regel",
          enabled: true,
          mediaTypes: [],
          extensions: [],
          docCategories: [],
          folder: "06_Neu/{year}",
          rename: "",
        },
      ],
    });

  async function saveBlueprint() {
    if (!bp) return;
    setSaving(true);
    setError(null);
    try {
      await api.setBlueprint(bp);
      setSavedBp(bp);
      setNotice({ text: "Blueprint gespeichert. Er gilt für die Dry-Run-Simulation in Schritt 5.", reclassify: false });
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setSaving(false);
    }
  }

  async function saveSettings() {
    if (!settings || !savedSettings) return;
    setSaving(true);
    setError(null);
    try {
      const affectsDocs = !same(settings, savedSettings);
      const stored = await api.setClassifierSettings(settings);
      setSavedSettings(stored);
      setSettings(stored);
      const hasDocs = (summary?.byMedia.find((m) => m.key === "DOCUMENT")?.files ?? 0) > 0;
      setNotice({
        text: hasDocs && affectsDocs ? "Gespeichert. Bereits analysierte Dokumente behalten ihre Kategorie, bis sie neu analysiert werden." : "Dokument-Regeln gespeichert.",
        reclassify: hasDocs && affectsDocs,
      });
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setSaving(false);
    }
  }

  async function reclassifyDocuments() {
    setError(null);
    setNotice(null);
    try {
      await api.resetClassification("DOCUMENTS");
      await classify.start();
      loadSummary();
    } catch (e) {
      setError(errorMessage(e));
    }
  }

  if (summary && summary.uniqueFiles === 0 && !classify.running) {
    return (
      <div className="mx-auto flex max-w-xl flex-col items-center gap-4 px-6 py-24 text-center">
        <ScanLine size={40} className="text-forge" />
        <h2 className="text-lg font-semibold text-white">Noch nichts zu sortieren</h2>
        <p className="text-sm text-muted">Sortier-Regeln arbeiten auf dem Index. Bitte zuerst unter „Laufwerke &amp; Scan“ die Quellen scannen.</p>
        <button type="button" onClick={onGoToScan} className="rounded-xl bg-forge px-5 py-2.5 text-sm font-semibold text-ink">
          Zu Laufwerke &amp; Scan
        </button>
      </div>
    );
  }

  const docs = summary?.byMedia.find((m) => m.key === "DOCUMENT");

  return (
    <div className="mx-auto flex max-w-[1500px] flex-col gap-5 p-6">
      <RunPanel classify={classify} summary={summary} otherJobRunning={otherJobRunning} onError={setError} />

      {error && (
        <div className="flex items-start gap-2 rounded-xl border border-bad/30 bg-bad/10 px-4 py-2.5 text-sm text-bad">
          <AlertTriangle size={16} className="mt-0.5 shrink-0" /> {error}
        </div>
      )}
      {notice && (
        <div className="flex flex-wrap items-center gap-3 rounded-xl border border-ok/30 bg-ok/10 px-4 py-2.5 text-sm text-ok">
          <CheckCircle2 size={16} className="shrink-0" /> {notice.text}
          {notice.reclassify && (
            <Btn primary disabled={locked || otherJobRunning} onClick={() => void reclassifyDocuments()}>
              <RotateCcw size={13} /> {formatCount(docs?.files ?? 0)} Dokumente neu analysieren
            </Btn>
          )}
          <button type="button" onClick={() => setNotice(null)} className="ml-auto text-xs text-ok/70 hover:text-ok">
            Ausblenden
          </button>
        </div>
      )}

      {summary && summary.classified > 0 && (
        <div className="grid gap-4 md:grid-cols-2 xl:grid-cols-4">
          <Breakdown title="Dateiarten" icon={<Tags size={13} />} rows={summary.byMedia} label={mediaLabel} empty="–" />
          <Breakdown
            title="Bilder nach Ausrichtung"
            icon={<ImageIcon size={13} />}
            rows={summary.byOrientation}
            label={(k) => ORIENTATION_LABEL[k] ?? k}
            empty="Keine Bilder analysiert."
          />
          <Breakdown
            title="Dokumente nach Kategorie"
            icon={<FileText size={13} />}
            rows={summary.byCategory}
            label={(k) => settings?.categories.find((c) => c.id === k)?.folder ?? k}
            empty="Keine Dokumente analysiert."
          />
          <Breakdown title="Erkannt über" icon={<Sparkles size={13} />} rows={summary.bySource} label={(k) => SOURCE_LABEL[k] ?? k} empty="–" />
        </div>
      )}

      <div className="grid items-start gap-5 lg:grid-cols-[minmax(0,1.1fr)_minmax(0,1fr)]">
        <Card
          title="Ziel-Struktur (Blueprint)"
          icon={<FolderTree size={16} />}
          actions={
            <>
              <Btn onClick={() => defaults && setBp(structuredClone(defaults.blueprint))} disabled={!defaults} title="Standard-Struktur 01_Bilder … 99_Unsortiert">
                <RotateCcw size={13} /> Standard
              </Btn>
              <Btn onClick={() => savedBp && setBp(savedBp)} disabled={!bpDirty}>
                <Undo2 size={13} /> Verwerfen
              </Btn>
              <Btn primary onClick={() => void saveBlueprint()} disabled={!bpDirty || saving || !!previewError}>
                <Save size={13} /> Speichern
              </Btn>
            </>
          }
        >
          {!bp || !defaults ? (
            <div className="text-xs text-dim">Lade …</div>
          ) : (
            <div className="flex flex-col gap-3">
              <p className="text-xs leading-relaxed text-muted">
                Regeln werden von oben nach unten geprüft, die erste passende entscheidet. Pfade mit „/“ trennen Unterordner. Ungültige Zeichen in Namen werden automatisch ersetzt.
              </p>
              <PlaceholderBar placeholders={defaults.placeholders} onInsert={insertPlaceholder} />
              <ul className="flex flex-col gap-2.5">
                {bp.rules.map((r, i) => (
                  <RuleCard
                    key={r.id}
                    rule={r}
                    index={i}
                    count={bp.rules.length}
                    categories={settings?.categories ?? []}
                    sampleFileId={sampleFor(r.id)}
                    stats={ruleStats.get(r.id)}
                    onChange={(nr) => updateRule(i, nr)}
                    onMove={(d) => moveRule(i, d)}
                    onRemove={() => setBp({ ...bp, rules: bp.rules.filter((_, j) => j !== i) })}
                    onFocusField={(f) => (focus.current = f)}
                  />
                ))}
              </ul>
              <div>
                <Btn onClick={addRule}>
                  <Plus size={13} /> Regel hinzufügen
                </Btn>
              </div>
              <div className="grid grid-cols-[88px_minmax(0,1fr)] items-center gap-3 rounded-xl border border-dashed border-line-hi p-3.5 text-xs">
                <span className="text-dim">Sonst nach</span>
                <div className="flex items-center gap-1.5">
                  <FolderOpen size={13} className="shrink-0 text-dim" />
                  <input
                    value={bp.fallbackFolder}
                    onChange={(e) => setBp({ ...bp, fallbackFolder: e.target.value })}
                    onFocus={(e) => (focus.current = { el: e.currentTarget, apply: (v) => setBp({ ...bp, fallbackFolder: v }) })}
                    className={`${inputCls} font-mono`}
                  />
                </div>
              </div>
            </div>
          )}
        </Card>

        <PreviewPanel preview={preview} loading={previewLoading} error={previewError} rules={bp?.rules ?? []} />
      </div>

      <Card
        title="Dokument-Klassifizierung"
        icon={<FileText size={16} />}
        actions={
          <>
            <Btn onClick={() => savedSettings && setSettings(savedSettings)} disabled={!settingsDirty}>
              <Undo2 size={13} /> Verwerfen
            </Btn>
            <Btn
              onClick={() => defaults && settings && setSettings({ ...settings, categories: structuredClone(defaults.settings.categories) })}
              disabled={!defaults}
              title="Kategorien und Stichwörter auf Werkseinstellung"
            >
              <RotateCcw size={13} /> Standard-Stichwörter
            </Btn>
            <Btn primary onClick={() => void saveSettings()} disabled={!settingsDirty || saving || locked} title={locked ? "Während der Analyse gesperrt" : undefined}>
              <Save size={13} /> Speichern
            </Btn>
          </>
        }
      >
        {!settings ? (
          <div className="text-xs text-dim">Lade …</div>
        ) : (
          <div className="grid gap-6 xl:grid-cols-[minmax(0,1.6fr)_minmax(0,1fr)]">
            <CategoryEditor categories={settings.categories} onChange={(categories) => setSettings({ ...settings, categories })} />
            <EnginePanel settings={settings} ocrAvailable={summary?.ocrAvailable ?? false} onChange={setSettings} />
          </div>
        )}
      </Card>
    </div>
  );
}
