import { Database } from "lucide-react";
import { BUILT_PHASE, NAV_ITEMS, type ViewId } from "../lib/nav";
import type { AppInfo } from "../lib/types";

interface Props {
  active: ViewId;
  onSelect: (id: ViewId) => void;
  info: AppInfo | null;
}

export default function Sidebar({ active, onSelect, info }: Props) {
  return (
    <aside className="flex w-60 shrink-0 flex-col border-r border-line bg-ink">
      <div className="flex items-center gap-3 px-5 pt-6 pb-7">
        <img src="/fileforge.png" alt="" className="h-11 w-11 drop-shadow-[0_4px_14px_rgba(255,107,43,0.35)]" draggable={false} />
        <div className="min-w-0">
          <div className="text-lg font-bold tracking-wide">
            File<span className="text-forge">Forge</span>
          </div>
          <span className="rounded-full border border-line-hi px-2 py-px font-mono text-[10px] text-muted">
            v{info?.version ?? "…"}
          </span>
        </div>
      </div>

      <nav className="flex flex-1 flex-col gap-1 px-3" aria-label="Hauptnavigation">
        {NAV_ITEMS.map((item) => {
          const isActive = item.id === active;
          const Icon = item.icon;
          return (
            <button
              key={item.id}
              type="button"
              onClick={() => onSelect(item.id)}
              title={item.phase > BUILT_PHASE ? `${item.label} (kommt in Phase ${item.phase})` : item.label}
              aria-current={isActive ? "page" : undefined}
              className={`group relative flex items-center gap-3 rounded-lg px-3 py-2.5 text-left text-sm transition-colors ${
                isActive ? "bg-panel text-white" : "text-muted hover:bg-panel/60 hover:text-white"
              }`}
            >
              <span
                className={`absolute top-2 bottom-2 left-0 w-[3px] rounded-full transition-colors ${
                  isActive ? "bg-forge" : "bg-transparent"
                }`}
              />
              <Icon size={18} className={isActive ? "text-forge" : "text-dim group-hover:text-muted"} />
              <span className="flex-1 truncate">
                <span className="mr-1 font-mono text-xs text-dim">{item.number}.</span>
                {item.label}
              </span>
            </button>
          );
        })}
      </nav>

      <div className="m-3 rounded-lg border border-line bg-panel/50 p-3 text-[11px] text-dim">
        <div className="mb-1 flex items-center gap-1.5 text-muted">
          <Database size={12} /> Index-Datenbank
        </div>
        <div className="truncate font-mono" title={info?.dbPath}>
          {info ? info.dbPath.split(/[\\/]/).pop() : "…"}
        </div>
        {info && (
          <div className="mt-1 font-mono uppercase">
            {info.journalMode} · Schema v{info.schemaVersion}
          </div>
        )}
      </div>
    </aside>
  );
}
