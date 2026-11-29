import { Archive, Info, Loader2, Pause, Play, RefreshCw, ShieldCheck, X } from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState, type DragEvent, type ReactNode } from "react";
import AddPathBar from "../components/AddPathBar";
import RootCard from "../components/RootCard";
import VolumeCard from "../components/VolumeCard";
import { api, errorMessage } from "../lib/api";
import type { PathInspection, Root, Volume } from "../lib/types";

interface Props {
  /** Called after any change to the roots, so the status bar can refresh. */
  onRootsChanged: () => void;
}

function samePath(a: string, b: string) {
  const norm = (p: string) => p.replace(/[\\/]+$/, "").toLowerCase();
  return norm(a) === norm(b);
}

function Section({ title, subtitle, action, children }: { title: string; subtitle?: string; action?: ReactNode; children: ReactNode }) {
  return (
    <section className="mb-10">
      <div className="mb-4 flex items-end justify-between gap-4">
        <div>
          <h2 className="text-sm font-semibold tracking-wider text-white uppercase">{title}</h2>
          {subtitle && <p className="mt-1 text-sm text-muted">{subtitle}</p>}
        </div>
        {action}
      </div>
      {children}
    </section>
  );
}

export default function DrivesView({ onRootsChanged }: Props) {
  const [roots, setRoots] = useState<Root[]>([]);
  const [loaded, setLoaded] = useState(false);
  const [volumes, setVolumes] = useState<Volume[] | null>(null);
  const [inspections, setInspections] = useState<Record<string, PathInspection>>({});
  const [banner, setBanner] = useState<string | null>(null);
  const [changingTarget, setChangingTarget] = useState(false);

  // Drag-to-reorder state: the live order while dragging, committed on drop.
  const [dragOrder, setDragOrder] = useState<number[] | null>(null);
  const [draggingId, setDraggingId] = useState<number | null>(null);
  const dragStartOrder = useRef<number[]>([]);

  const sources = useMemo(() => roots.filter((r) => r.role === "SOURCE"), [roots]);
  const target = useMemo(() => roots.find((r) => r.role === "TARGET") ?? null, [roots]);

  const orderedSources = useMemo(() => {
    if (!dragOrder) return sources;
    const byId = new Map(sources.map((s) => [s.id, s]));
    return dragOrder.map((id) => byId.get(id)).filter((s): s is Root => !!s);
  }, [sources, dragOrder]);

  const inspect = useCallback((paths: string[]) => {
    for (const path of paths) {
      api
        .inspectPath(path)
        .then((res) => setInspections((prev) => ({ ...prev, [path]: res })))
        .catch((err) =>
          setInspections((prev) => ({
            ...prev,
            [path]: {
              input: path,
              normalized: path,
              kind: "LOCAL",
              status: "ERROR",
              message: errorMessage(err),
              totalBytes: null,
              availableBytes: null,
            },
          })),
        );
    }
  }, []);

  const loadRoots = useCallback(async () => {
    try {
      const list = await api.listRoots();
      setRoots(list);
      setLoaded(true);
      return list;
    } catch (err) {
      setBanner(errorMessage(err));
      setLoaded(true);
      return [];
    }
  }, []);

  const loadVolumes = useCallback(async () => {
    setVolumes(null);
    try {
      setVolumes(await api.listVolumes());
    } catch (err) {
      setVolumes([]);
      setBanner(errorMessage(err));
    }
  }, []);

  const refreshAll = useCallback(async () => {
    setInspections({});
    const list = await loadRoots();
    inspect(list.map((r) => r.path));
    void loadVolumes();
  }, [loadRoots, loadVolumes, inspect]);

  useEffect(() => {
    void refreshAll();
  }, [refreshAll]);

  /** Runs a mutation, reloads the list and probes newly added paths. */
  async function mutate(action: () => Promise<unknown>) {
    await action();
    const list = await loadRoots();
    inspect(list.map((r) => r.path).filter((p) => !inspections[p]));
    onRootsChanged();
  }

  async function quickAdd(role: "SOURCE" | "TARGET", path: string) {
    setBanner(null);
    try {
      await mutate(() => (role === "SOURCE" ? api.addSource(path) : api.setTarget(path)));
    } catch (err) {
      setBanner(errorMessage(err));
    }
  }

  async function commitOrder(ids: number[]) {
    const current = sources.map((s) => s.id);
    if (ids.join() === current.join()) return;
    try {
      setRoots(await api.reorderSources(ids));
      onRootsChanged();
    } catch (err) {
      setBanner(errorMessage(err));
      await loadRoots();
    }
  }

  function move(index: number, delta: -1 | 1) {
    const ids = sources.map((s) => s.id);
    const j = index + delta;
    if (j < 0 || j >= ids.length) return;
    [ids[index], ids[j]] = [ids[j], ids[index]];
    void commitOrder(ids);
  }

  function dragHandlers(root: Root) {
    return {
      isDragging: draggingId === root.id,
      onDragStart: (e: DragEvent) => {
        e.dataTransfer.effectAllowed = "move";
        e.dataTransfer.setData("text/plain", String(root.id));
        dragStartOrder.current = sources.map((s) => s.id);
        setDragOrder(dragStartOrder.current);
        setDraggingId(root.id);
      },
      onDragOver: (e: DragEvent) => {
        if (draggingId === null) return;
        e.preventDefault();
        if (draggingId === root.id) return;
        setDragOrder((prev) => {
          const order = [...(prev ?? sources.map((s) => s.id))];
          const from = order.indexOf(draggingId);
          const to = order.indexOf(root.id);
          if (from < 0 || to < 0) return prev;
          order.splice(from, 1);
          order.splice(to, 0, draggingId);
          return order;
        });
      },
      onDragEnd: () => {
        const finalOrder = dragOrder;
        setDraggingId(null);
        setDragOrder(null);
        if (finalOrder) void commitOrder(finalOrder);
      },
    };
  }

  function usedAs(volume: Volume): "SOURCE" | "TARGET" | null {
    const hit = roots.find((r) => samePath(r.path, volume.mountPoint));
    return hit ? hit.role : null;
  }

  const onlineSources = sources.filter((s) => inspections[s.path]?.status === "OK").length;
  const targetOnline = target ? inspections[target.path]?.status === "OK" : false;
  const ready = sources.length > 0 && !!target;

  return (
    <div className="mx-auto max-w-6xl px-8 py-8">
      {banner && (
        <div className="mb-6 flex items-start gap-3 rounded-xl border border-bad/30 bg-bad/10 px-4 py-3 text-sm text-bad">
          <Info size={16} className="mt-0.5 shrink-0" />
          <span className="flex-1">{banner}</span>
          <button type="button" onClick={() => setBanner(null)} className="text-bad/70 hover:text-bad" aria-label="Schließen">
            <X size={16} />
          </button>
        </div>
      )}

      <Section
        title="Quellen"
        subtitle="Laufwerke und Ordner, die konsolidiert werden. Bei Duplikaten gewinnt die Quelle mit der höchsten Priorität (1)."
      >
        <div className="flex flex-col gap-3">
          {!loaded && (
            <div className="flex items-center gap-2 text-sm text-muted">
              <Loader2 size={14} className="animate-spin" /> Lade …
            </div>
          )}
          {loaded && sources.length === 0 && (
            <div className="rounded-2xl border border-dashed border-line-hi px-6 py-8 text-center text-sm text-muted">
              Noch keine Quelle. Füge unten einen Pfad hinzu oder wähle ein erkanntes Laufwerk.
            </div>
          )}
          {orderedSources.map((root, i) => (
            <RootCard
              key={root.id}
              root={root}
              inspection={inspections[root.path]}
              onRename={(label) => mutate(() => api.updateLabel(root.id, label))}
              onRemove={() => mutate(() => api.removeRoot(root.id))}
              onMove={(d) => move(i, d)}
              canMoveUp={i > 0}
              canMoveDown={i < orderedSources.length - 1}
              drag={sources.length > 1 ? dragHandlers(root) : undefined}
              removeHint="Entfernt die Quelle und ihren Index aus FileForge. Dateien auf dem Laufwerk bleiben unberührt."
            />
          ))}
          <AddPathBar mode="SOURCE" onSubmit={(path, label) => mutate(() => api.addSource(path, label))} />
        </div>
      </Section>

      <Section title="Ziel-Tresor" subtitle="Das große Ziellaufwerk, in das sortiert kopiert wird. Es gibt genau einen.">
        {target && !changingTarget ? (
          <div className="flex flex-col gap-2">
            <RootCard
              root={target}
              inspection={inspections[target.path]}
              onRename={(label) => mutate(() => api.updateLabel(target.id, label))}
              onRemove={() => mutate(() => api.removeRoot(target.id))}
              removeHint="Entfernt den Ziel-Tresor aus FileForge. Dateien bleiben unberührt."
            />
            <button
              type="button"
              onClick={() => setChangingTarget(true)}
              className="self-start px-1 text-xs text-cyan/80 hover:text-cyan"
            >
              Anderes Ziel wählen …
            </button>
          </div>
        ) : (
          <div className="rounded-2xl border border-dashed border-cyan/30 bg-cyan/[0.03] p-4">
            <div className="mb-3 flex items-center gap-2 text-sm text-muted">
              <Archive size={16} className="text-cyan" />
              {target
                ? `Ersetzt „${target.displayName}“. Der bisherige Index des alten Ziels wird verworfen, Dateien bleiben unberührt.`
                : "Noch kein Ziel festgelegt."}
            </div>
            <AddPathBar
              mode="TARGET"
              autoFocus={changingTarget}
              onCancel={changingTarget ? () => setChangingTarget(false) : undefined}
              onSubmit={async (path, label) => {
                await mutate(() => api.setTarget(path, label));
                setChangingTarget(false);
              }}
            />
          </div>
        )}
      </Section>

      <Section
        title="Erkannte Laufwerke"
        subtitle="Netzlaufwerke ohne Laufwerksbuchstaben oben per \\server\freigabe hinzufügen."
        action={
          <button
            type="button"
            onClick={() => void refreshAll()}
            className="flex items-center gap-1.5 rounded-lg border border-line px-3 py-1.5 text-xs text-muted transition-colors hover:border-line-hi hover:text-white"
          >
            <RefreshCw size={13} /> Aktualisieren
          </button>
        }
      >
        {volumes === null ? (
          <div className="flex items-center gap-2 text-sm text-muted">
            <Loader2 size={14} className="animate-spin" /> Suche Laufwerke …
          </div>
        ) : volumes.length === 0 ? (
          <p className="text-sm text-muted">Keine Laufwerke gefunden.</p>
        ) : (
          <div className="grid grid-cols-[repeat(auto-fill,minmax(260px,1fr))] gap-4">
            {volumes.map((v) => (
              <VolumeCard
                key={v.mountPoint}
                volume={v}
                usedAs={usedAs(v)}
                onAddSource={() => void quickAdd("SOURCE", v.mountPoint)}
                onSetTarget={() => void quickAdd("TARGET", v.mountPoint)}
              />
            ))}
          </div>
        )}
      </Section>

      <Section title="Scan">
        <div className="flex flex-wrap items-center gap-6 rounded-2xl border border-line bg-panel p-5">
          <div className="flex min-w-0 flex-1 flex-col gap-1.5 text-sm">
            <div className="flex items-center gap-2 text-white">
              <ShieldCheck size={16} className={ready ? "text-ok" : "text-dim"} />
              {ready ? "Bereit für den Scan" : "Mindestens eine Quelle und ein Ziel festlegen"}
            </div>
            <div className="font-mono text-xs text-muted">
              {sources.length} Quelle(n), {onlineSources} online · Ziel {target ? (targetOnline ? "online" : "nicht erreichbar") : "fehlt"}
            </div>
            <div className="text-xs text-dim">Der parallele Scanner mit Live-Fortschritt kommt in Phase 2. Es werden nie Dateien verändert.</div>
          </div>
          <div className="flex gap-2">
            <button
              type="button"
              disabled
              title="Verfügbar ab Phase 2"
              className="flex items-center gap-2 rounded-xl bg-forge px-5 py-2.5 text-sm font-semibold text-ink forge-glow disabled:cursor-not-allowed disabled:opacity-35 disabled:shadow-none"
            >
              <Play size={16} /> Scan starten
            </button>
            <button
              type="button"
              disabled
              title="Verfügbar ab Phase 2"
              className="flex items-center gap-2 rounded-xl border border-line-hi px-4 py-2.5 text-sm text-muted disabled:cursor-not-allowed disabled:opacity-35"
            >
              <Pause size={16} /> Pause
            </button>
          </div>
        </div>
      </Section>
    </div>
  );
}
