import { useCallback, useEffect, useState } from "react";
import Sidebar from "./components/Sidebar";
import StatusBar from "./components/StatusBar";
import { useClassify } from "./hooks/useClassify";
import { useDedupe } from "./hooks/useDedupe";
import { useMigrate } from "./hooks/useMigrate";
import { useScan } from "./hooks/useScan";
import { api } from "./lib/api";
import { NAV_ITEMS, type ViewId } from "./lib/nav";
import type { AppInfo, IndexStats, OllamaStatus } from "./lib/types";
import ClassifyRulesView from "./views/ClassifyRulesView";
import ComingSoonView from "./views/ComingSoonView";
import DrivesView from "./views/DrivesView";
import DuplicatesView from "./views/DuplicatesView";
import PreviewStartView from "./views/PreviewStartView";
import TreeSizeView from "./views/TreeSizeView";

const OLLAMA_POLL_MS = 30_000;

export default function App() {
  const [view, setView] = useState<ViewId>("drives");
  const [info, setInfo] = useState<AppInfo | null>(null);
  const [stats, setStats] = useState<IndexStats | null>(null);
  const [ollama, setOllama] = useState<OllamaStatus | null>(null);

  const refreshStats = useCallback(() => {
    api.indexStats().then(setStats).catch(() => setStats(null));
  }, []);

  const refreshOllama = useCallback(() => {
    api
      .checkOllama()
      .then(setOllama)
      .catch(() => setOllama({ connected: false, url: "http://localhost:11434", version: null }));
  }, []);

  useEffect(() => {
    api.appInfo().then(setInfo).catch(() => setInfo(null));
    refreshStats();
    refreshOllama();
    const t = window.setInterval(refreshOllama, OLLAMA_POLL_MS);
    return () => window.clearInterval(t);
  }, [refreshStats, refreshOllama]);

  const scan = useScan(refreshStats);
  const dedupe = useDedupe(refreshStats);
  const classify = useClassify(refreshStats);
  const migrate = useMigrate(refreshStats);

  const item = NAV_ITEMS.find((n) => n.id === view)!;

  return (
    <div className="flex h-full">
      <Sidebar active={view} onSelect={setView} info={info} />
      <div className="flex min-w-0 flex-1 flex-col bg-[radial-gradient(ellipse_at_top_right,rgba(255,107,43,0.06),transparent_55%)]">
        <StatusBar
          title={`${item.number}. ${item.label}`}
          stats={stats}
          ollama={ollama}
          onRefresh={() => {
            refreshStats();
            refreshOllama();
          }}
        />
        <main className={`min-h-0 flex-1 ${view === "treesize" ? "overflow-hidden" : "overflow-y-auto"}`}>
          {view === "drives" ? (
            <DrivesView onRootsChanged={refreshStats} scan={scan} />
          ) : view === "treesize" ? (
            <TreeSizeView version={scan.version} onGoToScan={() => setView("drives")} />
          ) : view === "duplicates" ? (
            <DuplicatesView
              dedupe={dedupe}
              scanVersion={scan.version}
              scanRunning={scan.running}
              onGoToScan={() => setView("drives")}
              onChanged={refreshStats}
            />
          ) : view === "rules" ? (
            <ClassifyRulesView
              classify={classify}
              scanVersion={scan.version}
              dedupeVersion={dedupe.version}
              otherJobRunning={scan.running || dedupe.running || migrate.running}
              onGoToScan={() => setView("drives")}
            />
          ) : view === "preview" ? (
            <PreviewStartView
              migrate={migrate}
              otherJobRunning={scan.running || dedupe.running || classify.running}
              scanVersion={scan.version}
              onGoTo={setView}
              onChanged={refreshStats}
            />
          ) : (
            <ComingSoonView item={item} />
          )}
        </main>
      </div>
    </div>
  );
}
