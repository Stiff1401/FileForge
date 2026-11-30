import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useState } from "react";
import { api } from "../lib/api";
import type { ClassifyFinished, ClassifyProgress } from "../lib/types";

export interface ClassifyController {
  running: boolean;
  paused: boolean;
  progress: ClassifyProgress | null;
  finished: ClassifyFinished | null;
  /** Increments after every finished run so views reload their data. */
  version: number;
  start: () => Promise<void>;
  pause: () => Promise<void>;
  resume: () => Promise<void>;
  cancel: () => Promise<void>;
}

/** App-wide classifier state fed by `classify://progress` / `classify://finished`. */
export function useClassify(onFinished?: () => void): ClassifyController {
  const [running, setRunning] = useState(false);
  const [paused, setPaused] = useState(false);
  const [progress, setProgress] = useState<ClassifyProgress | null>(null);
  const [finished, setFinished] = useState<ClassifyFinished | null>(null);
  const [version, setVersion] = useState(0);

  useEffect(() => {
    let disposed = false;
    const unlisten: Array<() => void> = [];

    api
      .classifyStatus()
      .then((s) => {
        if (disposed) return;
        setRunning(s.running);
        setPaused(s.paused);
        setProgress(s.lastProgress);
      })
      .catch(() => undefined);

    listen<ClassifyProgress>("classify://progress", (e) => {
      setRunning(true);
      setProgress(e.payload);
      setPaused(e.payload.paused);
    })
      .then((u) => (disposed ? u() : unlisten.push(u)))
      .catch(() => undefined);

    listen<ClassifyFinished>("classify://finished", (e) => {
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

  const start = useCallback(async () => {
    setFinished(null);
    setProgress(null);
    await api.startClassify();
    setRunning(true);
    setPaused(false);
  }, []);

  const pause = useCallback(async () => {
    await api.pauseClassify();
    setPaused(true);
  }, []);

  const resume = useCallback(async () => {
    await api.resumeClassify();
    setPaused(false);
  }, []);

  const cancel = useCallback(async () => {
    await api.cancelClassify();
  }, []);

  return { running, paused, progress, finished, version, start, pause, resume, cancel };
}
