import {
  createColumnHelper,
  flexRender,
  getCoreRowModel,
  getExpandedRowModel,
  useReactTable,
  type ExpandedState,
  type Row,
} from "@tanstack/react-table";
import { useVirtualizer } from "@tanstack/react-virtual";
import { Ban, ChevronRight, File, Folder, FolderOpen, Loader2, MoreHorizontal } from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api, errorMessage } from "../../lib/api";
import { isExcluded } from "../../lib/exclusions";
import { formatBytes, formatCount, formatDate, shareColor } from "../../lib/format";
import type { DirListing, TreeNode } from "../../lib/types";

interface Props {
  focusDirId: number;
  exclusions: string[];
  /** Changes after a scan so cached listings are dropped. */
  version: number;
  onZoom: (dirId: number) => void;
  onContext: (node: TreeNode, x: number, y: number) => void;
}

const ROW_HEIGHT = 32;
const GRID = "minmax(320px,1fr) 110px 120px 100px 90px 110px";

function rowKey(n: TreeNode): string {
  return `${n.kind[0]}${n.id}`;
}

/** Turns a listing into rows, adding a summary row for files left out. */
function toRows(listing: DirListing): TreeNode[] {
  const rows = [...listing.children];
  if (listing.hiddenFiles > 0) {
    rows.push({
      id: -listing.dir.id,
      kind: "OTHER",
      name: `${formatCount(listing.hiddenFiles)} weitere kleine Dateien`,
      path: listing.dir.path,
      sizeBytes: listing.hiddenBytes,
      fileCount: listing.hiddenFiles,
      folderCount: 0,
      modifiedAt: null,
      percentOfParent: listing.dir.sizeBytes > 0 ? (listing.hiddenBytes / listing.dir.sizeBytes) * 100 : 0,
      extension: null,
      excluded: false,
      hasChildren: false,
    });
  }
  return rows;
}

const col = createColumnHelper<TreeNode>();

/** TreeSize-style expandable folder table, virtualized for large folders. */
export default function TreeTable({ focusDirId, exclusions, version, onZoom, onContext }: Props) {
  const [children, setChildren] = useState<Record<number, TreeNode[]>>({});
  const [loading, setLoading] = useState<Set<number>>(new Set());
  const [expanded, setExpanded] = useState<ExpandedState>({});
  const [error, setError] = useState<string | null>(null);
  const scrollRef = useRef<HTMLDivElement>(null);

  const load = useCallback(async (dirId: number) => {
    setLoading((s) => new Set(s).add(dirId));
    try {
      const listing = await api.listChildren(dirId);
      setChildren((m) => ({ ...m, [dirId]: toRows(listing) }));
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setLoading((s) => {
        const n = new Set(s);
        n.delete(dirId);
        return n;
      });
    }
  }, []);

  // New focus or new scan data: start over.
  useEffect(() => {
    setChildren({});
    setExpanded({});
    setError(null);
    void load(focusDirId);
  }, [focusDirId, version, load]);

  const toggle = useCallback(
    (row: Row<TreeNode>) => {
      const n = row.original;
      if (n.kind !== "DIR") return;
      if (!row.getIsExpanded() && !children[n.id]) void load(n.id);
      row.toggleExpanded();
    },
    [children, load],
  );

  const columns = useMemo(
    () => [
      col.display({
        id: "name",
        header: "Name",
        cell: ({ row }) => {
          const n = row.original;
          const excluded = n.kind !== "OTHER" && isExcluded(n.path, exclusions);
          const isLoading = n.kind === "DIR" && loading.has(n.id);
          const Icon = n.kind === "DIR" ? (row.getIsExpanded() ? FolderOpen : Folder) : n.kind === "FILE" ? File : MoreHorizontal;
          return (
            <div className="relative flex h-full items-center" style={{ paddingLeft: row.depth * 18 }}>
              <div
                className="absolute inset-y-1 left-0 rounded-sm opacity-25"
                style={{ width: `${Math.max(n.percentOfParent, 0.3)}%`, background: shareColor(n.percentOfParent) }}
              />
              <button
                type="button"
                tabIndex={-1}
                onClick={(e) => {
                  e.stopPropagation();
                  toggle(row);
                }}
                className={`relative mr-1 flex h-5 w-5 shrink-0 items-center justify-center rounded text-dim hover:text-white ${
                  row.getCanExpand() ? "" : "invisible"
                }`}
                aria-label={row.getIsExpanded() ? "Zuklappen" : "Aufklappen"}
              >
                {isLoading ? <Loader2 size={13} className="animate-spin" /> : <ChevronRight size={14} className={row.getIsExpanded() ? "rotate-90" : ""} />}
              </button>
              <Icon size={15} className={`relative mr-2 shrink-0 ${n.kind === "DIR" ? "text-forge/90" : "text-dim"}`} />
              <span className={`relative truncate ${excluded ? "text-dim line-through" : n.kind === "OTHER" ? "text-muted italic" : "text-white"}`}>
                {n.name}
              </span>
              {excluded && <Ban size={12} className="relative ml-1.5 shrink-0 text-warn" aria-label="Ausgeschlossen" />}
            </div>
          );
        },
      }),
      col.accessor("sizeBytes", {
        header: "Größe",
        cell: (c) => <span className="font-mono text-white">{formatBytes(c.getValue())}</span>,
      }),
      col.accessor("percentOfParent", {
        header: "Anteil",
        cell: (c) => {
          const v = c.getValue();
          return (
            <div className="flex items-center gap-2">
              <div className="h-1.5 w-12 overflow-hidden rounded-full bg-line">
                <div className="h-full rounded-full" style={{ width: `${v}%`, background: shareColor(v) }} />
              </div>
              <span className="font-mono">{v.toLocaleString("de-DE", { maximumFractionDigits: 1 })} %</span>
            </div>
          );
        },
      }),
      col.accessor("fileCount", {
        header: "Dateien",
        cell: (c) => (c.row.original.kind === "FILE" ? "" : <span className="font-mono">{formatCount(c.getValue())}</span>),
      }),
      col.accessor("folderCount", {
        header: "Ordner",
        cell: (c) => (c.row.original.kind === "DIR" ? <span className="font-mono">{formatCount(c.getValue())}</span> : ""),
      }),
      col.accessor("modifiedAt", {
        header: "Geändert",
        cell: (c) => <span className="font-mono">{formatDate(c.getValue())}</span>,
      }),
    ],
    [exclusions, loading, toggle],
  );

  const data = useMemo(() => children[focusDirId] ?? [], [children, focusDirId]);

  const table = useReactTable({
    data,
    columns,
    state: { expanded },
    onExpandedChange: setExpanded,
    getRowId: rowKey,
    getSubRows: (n) => (n.kind === "DIR" ? children[n.id] : undefined),
    getRowCanExpand: (r) => r.original.kind === "DIR" && r.original.hasChildren,
    getCoreRowModel: getCoreRowModel(),
    getExpandedRowModel: getExpandedRowModel(),
  });

  const rows = table.getRowModel().rows;
  const virtualizer = useVirtualizer({
    count: rows.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => ROW_HEIGHT,
    overscan: 24,
  });

  return (
    <div className="flex h-full flex-col overflow-hidden rounded-xl border border-line bg-panel">
      <div
        className="grid shrink-0 border-b border-line px-3 py-2 text-[11px] tracking-wider text-dim uppercase"
        style={{ gridTemplateColumns: GRID }}
      >
        {table.getFlatHeaders().map((h) => (
          <div key={h.id} className={h.id === "name" ? "" : "px-2"}>
            {flexRender(h.column.columnDef.header, h.getContext())}
          </div>
        ))}
      </div>
      <div ref={scrollRef} className="min-h-0 flex-1 overflow-auto">
        {error && <div className="p-4 text-sm text-bad">{error}</div>}
        {!error && rows.length === 0 && (
          <div className="flex items-center gap-2 p-4 text-sm text-muted">
            {loading.has(focusDirId) ? (
              <>
                <Loader2 size={14} className="animate-spin" /> Lade …
              </>
            ) : (
              "Dieser Ordner ist leer."
            )}
          </div>
        )}
        <div style={{ height: virtualizer.getTotalSize(), position: "relative" }}>
          {virtualizer.getVirtualItems().map((vi) => {
            const row = rows[vi.index];
            const n = row.original;
            return (
              <div
                key={row.id}
                className="absolute inset-x-0 grid items-center px-3 text-xs text-muted hover:bg-panel-hi"
                style={{ height: ROW_HEIGHT, transform: `translateY(${vi.start}px)`, gridTemplateColumns: GRID }}
                onDoubleClick={() => n.kind === "DIR" && onZoom(n.id)}
                onClick={() => toggle(row)}
                onContextMenu={(e) => {
                  e.preventDefault();
                  if (n.kind !== "OTHER") onContext(n, e.clientX, e.clientY);
                }}
              >
                {row.getVisibleCells().map((cell) => (
                  <div key={cell.id} className={`h-full min-w-0 ${cell.column.id === "name" ? "" : "flex items-center px-2"}`}>
                    {flexRender(cell.column.columnDef.cell, cell.getContext())}
                  </div>
                ))}
              </div>
            );
          })}
        </div>
      </div>
    </div>
  );
}
