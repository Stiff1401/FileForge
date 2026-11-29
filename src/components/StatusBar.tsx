import { Bot, Copy, Files, HardDrive, RefreshCw } from "lucide-react";
import type { ReactNode } from "react";
import { formatBytes, formatCount } from "../lib/format";
import type { IndexStats, OllamaStatus } from "../lib/types";

interface Props {
  title: string;
  stats: IndexStats | null;
  ollama: OllamaStatus | null;
  onRefresh: () => void;
}

function Stat({ icon, label, value, hint }: { icon: ReactNode; label: string; value: string; hint?: string }) {
  return (
    <div className="flex items-center gap-2" title={hint}>
      <span className="text-dim">{icon}</span>
      <span className="text-muted">{label}</span>
      <span className="font-mono text-white">{value}</span>
    </div>
  );
}

export default function StatusBar({ title, stats, ollama, onRefresh }: Props) {
  return (
    <header className="flex h-14 shrink-0 items-center gap-6 border-b border-line bg-ink/80 px-6 text-xs backdrop-blur">
      <h1 className="mr-auto truncate text-base font-semibold text-white">{title}</h1>

      <Stat icon={<Files size={14} />} label="Indiziert" value={stats ? formatCount(stats.totalFiles) : "–"} />
      <Stat icon={<HardDrive size={14} />} label="Gesamt" value={stats ? formatBytes(stats.totalBytes) : "–"} />
      <Stat
        icon={<Copy size={14} />}
        label="Duplikate"
        value={stats ? formatCount(stats.duplicateFiles) : "–"}
        hint={stats ? `${formatBytes(stats.duplicateBytes)} einsparbar` : undefined}
      />

      <span
        className={`flex items-center gap-1.5 rounded-full border px-2.5 py-1 ${
          ollama?.connected ? "border-ok/40 bg-ok/10 text-ok" : "border-line-hi bg-panel text-muted"
        }`}
        title={ollama ? `${ollama.url}${ollama.version ? ` · Version ${ollama.version}` : ""}` : "Wird geprüft …"}
      >
        <Bot size={13} />
        Ollama: {ollama === null ? "…" : ollama.connected ? "Connected" : "Offline"}
      </span>

      <button
        type="button"
        onClick={onRefresh}
        className="rounded-md p-1.5 text-dim transition-colors hover:bg-panel hover:text-white"
        title="Statistik aktualisieren"
      >
        <RefreshCw size={14} />
      </button>
    </header>
  );
}
