import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useState } from "react";
import { api } from "../lib/api";
import type { DedupeFinished, DedupeProgress } from "../lib/types";

export interface DedupeController {
  running: boolean;
  paused: boolean;
  progress: DedupeProgress | null;
  finished: DedupeFinished | null;
  /** Increments after every finished run so views reload their data. */
  version: number;
  start: (minSizeBytes?: number) => Promise<void>;
  pause: () => Promise<void>;
  resume: () => Promise<void>;
  cancel: () => Promise<void>;
}

/** App-wide duplicate-search state fed by `dedupe://progress` / `dedupe://finished`. */
export function useDedupe(onFinished?: () => void): DedupeController {
  const [running, setRunning] = useState(false);
  const [paused, setPaused] = useState(false);
  const [progress, setProgress] = useState<DedupeProgress | null>(null);
  const [finished, setFinished] = useState<DedupeFinished | null>(null);
  const [version, setVersion] = useState(0);

  useEffect(() => {
    let disposed = false;
    const unlisten: Array<() => void> = [];

    api
      .dedupeStatus()
      .then((s) => {
        if (disposed) return;
        setRunning(s.running);
        setPaused(s.paused);
        setProgress(s.lastProgress);
      })
      .catch(() => undefined);

    listen<DedupeProgress>("dedupe://progress", (e) => {
      setRunning(true);
      setProgress(e.payload);
      setPaused(e.payload.paused);
    })
      .then((u) => (disposed ? u() : unlisten.push(u)))
      .catch(() => undefined);

    listen<DedupeFinished>("dedupe://finished", (e) => {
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

  const start = useCallback(async (minSizeBytes?: number) => {
    setFinished(null);
    setProgress(null);
    await api.startDedupe(minSizeBytes);
    setRunning(true);
    setPaused(false);
  }, []);

  const pause = useCallback(async () => {
    await api.pauseDedupe();
    setPaused(true);
  }, []);

  const resume = useCallback(async () => {
    await api.resumeDedupe();
    setPaused(false);
  }, []);

  const cancel = useCallback(async () => {
    await api.cancelDedupe();
  }, []);

  return { running, paused, progress, finished, version, start, pause, resume, cancel };
}
