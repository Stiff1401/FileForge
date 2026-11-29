import { Archive, ArrowUp, ChevronRight, CircleDot, FolderTree, HardDrive, LayoutGrid, ListOrdered, Loader2, Network, ScanLine } from "lucide-react";
import { useCallback, useEffect, useMemo, useState } from "react";
import ContextMenu, { type MenuTarget } from "../components/treesize/ContextMenu";
import { hueFor, segmentColor } from "../components/treesize/colors";
import Sunburst from "../components/treesize/Sunburst";
import TopFiles from "../components/treesize/TopFiles";
import Treemap from "../components/treesize/Treemap";
import TreeTable from "../components/treesize/TreeTable";
import { api, errorMessage, revealInExplorer } from "../lib/api";
import { isExcluded } from "../lib/exclusions";
import { formatBytes, formatCount, formatDate } from "../lib/format";
import type { ChartNode, Crumb, ScannedRoot } from "../lib/types";

type Tab = "ring" | "treemap" | "tree" | "top";

const TABS: { id: Tab; label: string; icon: typeof CircleDot }[] = [
  { id: "ring", label: "Ring", icon: CircleDot },
  { id: "treemap", label: "Treemap", icon: LayoutGrid },
  { id: "tree", label: "Baum", icon: FolderTree },
  { id: "top", label: "Top 100", icon: ListOrdered },
];

interface Props {
  /** Increments after each scan. */
  version: number;
  onGoToScan: () => void;
}

export default function TreeSizeView({ version, onGoToScan }: Props) {
  const [roots, setRoots] = useState<ScannedRoot[] | null>(null);
  const [rootId, setRootId] = useState<number | null>(null);
  const [focus, setFocus] = useState<number | null>(null);
  const [crumbs, setCrumbs] = useState<Crumb[]>([]);
  const [chart, setChart] = useState<ChartNode | null>(null);
  const [chartLoading, setChartLoading] = useState(false);
  const [tab, setTab] = useState<Tab>("ring");
  const [hovered, setHovered] = useState<ChartNode | null>(null);
  const [exclusions, setExclusions] = useState<string[]>([]);
  const [menu, setMenu] = useState<MenuTarget | null>(null);
  const [error, setError] = useState<string | null>(null);

  const scanned = useMemo(() => (roots ?? []).filter((r) => r.dirId !== null), [roots]);
  const root = scanned.find((r) => r.rootId === rootId) ?? null;

  const loadExclusions = useCallback(() => {
    api.listExclusions().then(setExclusions).catch(() => undefined);
  }, []);

  // Roots: on mount and after every scan. Keep the selection if it still exists.
  useEffect(() => {
    let alive = true;
    api
      .scannedRoots()
      .then((list) => {
        if (!alive) return;
        setRoots(list);
        const withData = list.filter((r) => r.dirId !== null);
        setRootId((cur) => {
          const keep = withData.find((r) => r.rootId === cur);
          return keep ? keep.rootId : (withData[0]?.rootId ?? null);
        });
        setFocus((cur) => {
          // After a rescan, folder ids change: fall back to the root folder.
          if (version > 0 || cur === null) return null;
          return cur;
        });
      })
      .catch((err) => alive && setError(errorMessage(err)));
    loadExclusions();
    return () => {
      alive = false;
    };
  }, [version, loadExclusions]);

  // Default focus: the selected root's folder.
  useEffect(() => {
    if (root && focus === null) setFocus(root.dirId);
  }, [root, focus]);

  // Chart + breadcrumbs for the focus.
  useEffect(() => {
    if (focus === null) {
      setChart(null);
      setCrumbs([]);
      return;
    }
    let alive = true;
    setChartLoading(true);
    setHovered(null);
    Promise.all([api.chart(focus), api.breadcrumbs(focus)])
      .then(([c, b]) => {
        if (!alive) return;
        setChart(c);
        setCrumbs(b);
        setError(null);
      })
      .catch((err) => alive && setError(errorMessage(err)))
      .finally(() => alive && setChartLoading(false));
    return () => {
      alive = false;
    };
  }, [focus, version]);

  const selectRoot = (r: ScannedRoot) => {
    setRootId(r.rootId);
    setFocus(r.dirId);
  };

  const goUp = crumbs.length > 1 ? () => setFocus(crumbs[crumbs.length - 2].id) : null;

  const openMenu = (name: string, path: string, isDir: boolean, dirId: number | null, x: number, y: number) =>
    setMenu({ name, path, isDir, dirId, x, y, excluded: isExcluded(path, exclusions) });

  async function toggleExclude(t: MenuTarget) {
    try {
      // Removing only works on the exact excluded path; a parent exclusion
      // must be lifted on the parent itself.
      if (t.excluded && !exclusions.some((e) => e.toLowerCase() === t.path.toLowerCase())) {
        setError("Dieser Eintrag ist über einen übergeordneten Ordner ausgeschlossen. Hebe den Ausschluss dort auf.");
        return;
      }
      const exact = exclusions.find((e) => e.toLowerCase() === t.path.toLowerCase()) ?? t.path;
      await api.setExcluded(t.excluded ? exact : t.path, t.isDir, !t.excluded);
      loadExclusions();
    } catch (err) {
      setError(errorMessage(err));
    }
  }

  async function reveal(t: MenuTarget) {
    try {
      await revealInExplorer(t.path);
    } catch (err) {
      setError(`Explorer konnte nicht geöffnet werden: ${errorMessage(err)}`);
    }
  }

  if (roots === null) {
    return (
      <div className="flex h-full items-center justify-center text-sm text-muted">
        <Loader2 size={16} className="mr-2 animate-spin" /> Lade Index …
      </div>
    );
  }

  if (scanned.length === 0) {
    return (
      <div className="flex h-full items-center justify-center p-8">
        <div className="max-w-md text-center">
          <div className="mx-auto mb-5 flex h-20 w-20 items-center justify-center rounded-3xl border border-line bg-panel text-forge">
            <ScanLine size={36} strokeWidth={1.5} />
          </div>
          <h2 className="text-xl font-semibold text-white">Noch nichts gescannt</h2>
          <p className="mt-2 text-sm text-muted">Starte zuerst einen Scan. Danach lädt diese Ansicht sofort aus dem Index.</p>
          <button type="button" onClick={onGoToScan} className="mt-5 rounded-xl bg-forge px-5 py-2.5 text-sm font-semibold text-ink forge-glow">
            Zu „Laufwerke & Scan“
          </button>
        </div>
      </div>
    );
  }

  const topChildren = chart?.children ?? [];

  return (
    <div className="flex h-full flex-col gap-4 px-6 py-5">
      {/* Roots */}
      <div className="flex shrink-0 gap-2 overflow-x-auto pb-1">
        {scanned.map((r) => {
          const active = r.rootId === rootId;
          const Icon = r.role === "TARGET" ? Archive : r.path.startsWith("\\\\") ? Network : HardDrive;
          return (
            <button
              key={r.rootId}
              type="button"
              onClick={() => selectRoot(r)}
              className={`flex shrink-0 items-center gap-2.5 rounded-xl border px-3.5 py-2 text-left transition-colors ${
                active ? (r.role === "TARGET" ? "border-cyan/50 bg-cyan/10" : "border-forge/50 bg-forge/10") : "border-line bg-panel hover:border-line-hi"
              }`}
              title={`${r.path}\nGescannt ${formatDate(r.lastScanAt, true)}`}
            >
              <Icon size={16} className={r.role === "TARGET" ? "text-cyan" : "text-forge"} />
              <div>
                <div className="text-sm font-semibold text-white">{r.displayName}</div>
                <div className="font-mono text-[11px] text-muted">
                  {formatBytes(r.totalBytes)} · {formatCount(r.fileCount)} Dateien
                </div>
              </div>
            </button>
          );
        })}
      </div>

      {/* Breadcrumbs + tabs */}
      <div className="flex shrink-0 items-center gap-3">
        <button
          type="button"
          disabled={!goUp}
          onClick={() => goUp?.()}
          className="rounded-lg border border-line p-1.5 text-muted hover:text-white disabled:opacity-30"
          title="Eine Ebene nach oben"
        >
          <ArrowUp size={15} />
        </button>
        <nav className="flex min-w-0 flex-1 items-center gap-0.5 overflow-x-auto text-sm" aria-label="Pfad">
          {crumbs.map((c, i) => (
            <span key={c.id} className="flex shrink-0 items-center">
              {i > 0 && <ChevronRight size={14} className="mx-0.5 text-dim" />}
              <button
                type="button"
                onClick={() => setFocus(c.id)}
                className={`rounded px-1.5 py-0.5 ${i === crumbs.length - 1 ? "font-semibold text-white" : "text-muted hover:bg-panel hover:text-white"}`}
                title={c.path}
              >
                {c.name}
              </button>
            </span>
          ))}
          {chartLoading && <Loader2 size={14} className="ml-2 animate-spin text-dim" />}
        </nav>
        <div className="flex shrink-0 rounded-xl border border-line bg-panel p-1">
          {TABS.map((t) => {
            const Icon = t.icon;
            return (
              <button
                key={t.id}
                type="button"
                onClick={() => setTab(t.id)}
                className={`flex items-center gap-1.5 rounded-lg px-3 py-1.5 text-xs ${
                  tab === t.id ? "bg-forge text-ink font-semibold" : "text-muted hover:text-white"
                }`}
              >
                <Icon size={14} /> {t.label}
              </button>
            );
          })}
        </div>
      </div>

      {error && (
        <div className="shrink-0 rounded-lg border border-bad/30 bg-bad/10 px-3 py-2 text-sm text-bad" onClick={() => setError(null)}>
          {error}
        </div>
      )}

      {/* Content */}
      <div className="min-h-0 flex-1">
        {tab === "ring" && chart && (
          <div className="flex h-full gap-5">
            <div className="flex w-80 shrink-0 flex-col overflow-hidden rounded-xl border border-line bg-panel">
              <div className="border-b border-line px-4 py-2.5 text-[11px] tracking-wider text-dim uppercase">
                Inhalt · {formatBytes(chart.sizeBytes)}
              </div>
              <ul className="min-h-0 flex-1 overflow-y-auto py-1">
                {topChildren.map((c, i) => {
                  const pct = chart.sizeBytes > 0 ? (c.sizeBytes / chart.sizeBytes) * 100 : 0;
                  const clickable = c.kind === "DIR" && c.id !== null;
                  const excluded = c.kind !== "OTHER" && isExcluded(c.path, exclusions);
                  return (
                    <li key={`${c.kind}-${c.id ?? i}`}>
                      <button
                        type="button"
                        onMouseEnter={() => setHovered(c)}
                        onMouseLeave={() => setHovered(null)}
                        onClick={() => clickable && setFocus(c.id!)}
                        onContextMenu={(e) => {
                          e.preventDefault();
                          if (c.kind !== "OTHER") openMenu(c.name, c.path, c.kind === "DIR", c.kind === "DIR" ? c.id : null, e.clientX, e.clientY);
                        }}
                        className={`flex w-full items-center gap-2.5 px-4 py-1.5 text-left text-sm hover:bg-panel-hi ${clickable ? "" : "cursor-default"}`}
                      >
                        <span
                          className="h-2.5 w-2.5 shrink-0 rounded-full"
                          style={{ background: segmentColor(hueFor(i, topChildren.length), 1, c.kind) }}
                        />
                        <span className={`min-w-0 flex-1 truncate ${excluded ? "text-dim line-through" : c.kind === "OTHER" ? "text-muted italic" : "text-white"}`}>
                          {c.name}
                        </span>
                        <span className="shrink-0 font-mono text-xs text-muted">{formatBytes(c.sizeBytes)}</span>
                        <span className="w-10 shrink-0 text-right font-mono text-[10px] text-dim">{pct.toFixed(pct < 10 ? 1 : 0)}%</span>
                      </button>
                    </li>
                  );
                })}
              </ul>
            </div>
            <div className="min-w-0 flex-1">
              <Sunburst
                data={chart}
                hovered={hovered}
                highlightPath={hovered && hovered.kind !== "OTHER" ? hovered.path : null}
                onHover={setHovered}
                onZoom={setFocus}
                onUp={goUp}
                onContext={(n, x, y) => openMenu(n.name, n.path, n.kind === "DIR", n.kind === "DIR" ? n.id : null, x, y)}
              />
            </div>
          </div>
        )}

        {tab === "treemap" && chart && (
          <Treemap
            data={chart}
            onZoom={setFocus}
            onContext={(n, x, y) => openMenu(n.name, n.path, n.kind === "DIR", n.kind === "DIR" ? n.id : null, x, y)}
          />
        )}

        {tab === "tree" && focus !== null && (
          <TreeTable
            focusDirId={focus}
            exclusions={exclusions}
            version={version}
            onZoom={setFocus}
            onContext={(n, x, y) => openMenu(n.name, n.path, n.kind === "DIR", n.kind === "DIR" ? n.id : null, x, y)}
          />
        )}

        {tab === "top" && focus !== null && root && (
          <TopFiles
            rootId={root.rootId}
            dirId={focus}
            exclusions={exclusions}
            version={version}
            onOpenDir={(dirId) => {
              setFocus(dirId);
              setTab("tree");
            }}
            onContext={(f, x, y) => openMenu(f.name, f.path, false, null, x, y)}
          />
        )}
      </div>

      {menu && (
        <ContextMenu
          target={menu}
          onClose={() => setMenu(null)}
          onReveal={(t) => void reveal(t)}
          onToggleExclude={(t) => void toggleExclude(t)}
          onZoom={setFocus}
        />
      )}
    </div>
  );
}
