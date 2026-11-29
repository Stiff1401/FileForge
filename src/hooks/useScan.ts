import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useState } from "react";
import { api } from "../lib/api";
import type { ScanFinished, ScanProgress } from "../lib/types";

export interface ScanController {
  running: boolean;
  paused: boolean;
  progress: ScanProgress | null;
  finished: ScanFinished | null;
  /** Increments after every finished scan so views can reload index data. */
  version: number;
  start: (rootIds?: number[]) => Promise<void>;
  pause: () => Promise<void>;
  resume: () => Promise<void>;
  cancel: () => Promise<void>;
}

/** App-wide scan state fed by `scan://progress` and `scan://finished`. */
export function useScan(onFinished?: () => void): ScanController {
  const [running, setRunning] = useState(false);
  const [paused, setPaused] = useState(false);
  const [progress, setProgress] = useState<ScanProgress | null>(null);
  const [finished, setFinished] = useState<ScanFinished | null>(null);
  const [version, setVersion] = useState(0);

  useEffect(() => {
    let disposed = false;
    const unlisten: Array<() => void> = [];

    api
      .scanStatus()
      .then((s) => {
        if (disposed) return;
        setRunning(s.running);
        setPaused(s.paused);
        setProgress(s.lastProgress);
      })
      .catch(() => undefined);

    listen<ScanProgress>("scan://progress", (e) => {
      setRunning(true);
      setProgress(e.payload);
      setPaused(e.payload.paused);
    })
      .then((u) => (disposed ? u() : unlisten.push(u)))
      .catch(() => undefined);

    listen<ScanFinished>("scan://finished", (e) => {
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
    // onFinished is intentionally read once; callers pass a stable callback.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const start = useCallback(async (rootIds?: number[]) => {
    setFinished(null);
    setProgress(null);
    await api.startScan(rootIds);
    setRunning(true);
    setPaused(false);
  }, []);

  const pause = useCallback(async () => {
    await api.pauseScan();
    setPaused(true);
  }, []);

  const resume = useCallback(async () => {
    await api.resumeScan();
    setPaused(false);
  }, []);

  const cancel = useCallback(async () => {
    await api.cancelScan();
  }, []);

  return { running, paused, progress, finished, version, start, pause, resume, cancel };
}
