import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import type { AppError, AppInfo, IndexStats, OllamaStatus, PathInspection, Root, Volume } from "./types";

/** Turns whatever `invoke` rejected with into a readable German message. */
export function errorMessage(err: unknown): string {
  if (err && typeof err === "object" && "message" in err) {
    return String((err as AppError).message);
  }
  if (typeof err === "string") return err;
  return "Unbekannter Fehler.";
}

export const api = {
  appInfo: () => invoke<AppInfo>("get_app_info"),
  listRoots: () => invoke<Root[]>("list_roots"),
  addSource: (path: string, label?: string | null) => invoke<Root>("add_source_root", { path, label: label ?? null }),
  setTarget: (path: string, label?: string | null) => invoke<Root>("set_target_root", { path, label: label ?? null }),
  updateLabel: (id: number, label: string | null) => invoke<Root>("update_root_label", { id, label }),
  removeRoot: (id: number) => invoke<void>("remove_root", { id }),
  reorderSources: (orderedIds: number[]) => invoke<Root[]>("reorder_sources", { orderedIds }),
  inspectPath: (path: string) => invoke<PathInspection>("inspect_path", { path }),
  listVolumes: () => invoke<Volume[]>("list_volumes"),
  indexStats: () => invoke<IndexStats>("get_index_stats"),
  checkOllama: () => invoke<OllamaStatus>("check_ollama"),
};

/** Native folder picker. Returns null when the user cancels. */
export async function pickFolder(title: string): Promise<string | null> {
  const selected = await open({ directory: true, multiple: false, title });
  return typeof selected === "string" ? selected : null;
}
