import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useState } from "react";
import { api } from "../lib/api";
import type { MigrateFinished, MigrateProgress } from "../lib/types";

export interface MigrateController {
  running: boolean;
  paused: boolean;
  progress: MigrateProgress | null;
  finished: MigrateFinished | null;
  /** Increments after every finished run so views reload their data. */
  version: number;
  start: (runId: number) => Promise<void>;
  rollback: (runId: number) => Promise<void>;
  pause: () => Promise<void>;
  resume: () => Promise<void>;
  cancel: () => Promise<void>;
}

/** App-wide copy/undo state fed by `migrate://progress` / `migrate://finished`. */
export function useMigrate(onFinished?: () => void): MigrateController {
  const [running, setRunning] = useState(false);
  const [paused, setPaused] = useState(false);
  const [progress, setProgress] = useState<MigrateProgress | null>(null);
  const [finished, setFinished] = useState<MigrateFinished | null>(null);
  const [version, setVersion] = useState(0);

  useEffect(() => {
    let disposed = false;
    const unlisten: Array<() => void> = [];

    api
      .migrationStatus()
      .then((s) => {
        if (disposed) return;
        setRunning(s.running);
        setPaused(s.paused);
        setProgress(s.lastProgress);
      })
      .catch(() => undefined);

    listen<MigrateProgress>("migrate://progress", (e) => {
      setRunning(true);
      setProgress(e.payload);
      setPaused(e.payload.paused);
    })
      .then((u) => (disposed ? u() : unlisten.push(u)))
      .catch(() => undefined);

    listen<MigrateFinished>("migrate://finished", (e) => {
      setRunning(false);
      setPaused(false);
      setFinished(e.payload);
      setVersion((v) => v + 1);
      onFinished?.();
    })
      .then((u) => (disposed ? u() : unlisten.push(u)))
      .catch(() => undefined);

    return () => {
      disposed = true;
      unlisten.forEach((u) => u());
    };
    // onFinished is read once; callers pass a stable callback.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const start = useCallback(async (runId: number) => {
    setFinished(null);
    setProgress(null);
    await api.startMigration(runId);
    setRunning(true);
    setPaused(false);
  }, []);

  const rollback = useCallback(async (runId: number) => {
    setFinished(null);
    setProgress(null);
    await api.rollbackMigration(runId);
    setRunning(true);
    setPaused(false);
  }, []);

  const pause = useCallback(async () => {
    await api.pauseMigration();
    setPaused(true);
  }, []);

  const resume = useCallback(async () => {
    await api.resumeMigration();
    setPaused(false);
  }, []);

  const cancel = useCallback(async () => {
    await api.cancelMigration();
  }, []);

  return { running, paused, progress, finished, version, start, rollback, pause, resume, cancel };
}
