import { invoke } from "@tauri-apps/api/core";
import { open, save } from "@tauri-apps/plugin-dialog";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import type {
  AppError,
  ItemFilter,
  ItemPage,
  MigrateStatus,
  MigrationOptions,
  PlanSummary,
  RunRow,
  AppInfo,
  Blueprint,
  BlueprintDefaults,
  BlueprintPreview,
  ClassifierSettings,
  ClassifyStatus,
  ClassifySummary,
  ResetScope,
  TemplateExample,
  ChartNode,
  Crumb,
  DedupeStatus,
  DirListing,
  DuplicateAction,
  DuplicateSummary,
  GroupFilter,
  GroupPage,
  IndexStats,
  LargeFile,
  OllamaStatus,
  PathInspection,
  ResolveResult,
  Root,
  ScanErrorRow,
  ScannedRoot,
  ScanStatus,
  Volume,
} from "./types";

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

  // Scan
  startScan: (rootIds?: number[]) => invoke<Root[]>("start_scan", { rootIds: rootIds ?? null }),
  pauseScan: () => invoke<void>("pause_scan"),
  resumeScan: () => invoke<void>("resume_scan"),
  cancelScan: () => invoke<void>("cancel_scan"),
  scanStatus: () => invoke<ScanStatus>("get_scan_status"),
  scanErrors: (rootId: number) => invoke<ScanErrorRow[]>("list_scan_errors", { rootId }),

  // TreeSize
  scannedRoots: () => invoke<ScannedRoot[]>("list_scanned_roots"),
  listChildren: (dirId: number, fileLimit?: number) => invoke<DirListing>("list_children", { dirId, fileLimit: fileLimit ?? null }),
  breadcrumbs: (dirId: number) => invoke<Crumb[]>("get_breadcrumbs", { dirId }),
  chart: (dirId: number, depth?: number) => invoke<ChartNode>("get_chart", { dirId, depth: depth ?? null }),
  largestFiles: (opts: { rootId?: number; dirId?: number; limit?: number }) =>
    invoke<LargeFile[]>("get_largest_files", { rootId: opts.rootId ?? null, dirId: opts.dirId ?? null, limit: opts.limit ?? null }),
  fileDir: (fileId: number) => invoke<number>("get_file_dir", { fileId }),
  setExcluded: (path: string, isDir: boolean, excluded: boolean) => invoke<void>("set_excluded", { path, isDir, excluded }),
  listExclusions: () => invoke<string[]>("list_exclusions"),

  // Duplicates
  startDedupe: (minSizeBytes?: number) => invoke<void>("start_dedupe", { minSizeBytes: minSizeBytes ?? null }),
  pauseDedupe: () => invoke<void>("pause_dedupe"),
  resumeDedupe: () => invoke<void>("resume_dedupe"),
  cancelDedupe: () => invoke<void>("cancel_dedupe"),
  dedupeStatus: () => invoke<DedupeStatus>("get_dedupe_status"),
  duplicateSummary: () => invoke<DuplicateSummary>("get_duplicate_summary"),
  duplicateGroups: (filter: GroupFilter) => invoke<GroupPage>("list_duplicate_groups", { filter }),
  setKeeper: (fileId: number) => invoke<ResolveResult>("set_duplicate_keeper", { fileId }),
  resetKeeper: (sha256: string) => invoke<ResolveResult>("reset_duplicate_keeper", { sha256 }),
  exportDuplicatesCsv: (path: string) => invoke<number>("export_duplicates_csv", { path }),
  setDuplicateAction: (action: DuplicateAction) => invoke<void>("set_duplicate_action", { action }),

  // Classification & blueprint
  startClassify: () => invoke<void>("start_classify"),
  pauseClassify: () => invoke<void>("pause_classify"),
  resumeClassify: () => invoke<void>("resume_classify"),
  cancelClassify: () => invoke<void>("cancel_classify"),
  classifyStatus: () => invoke<ClassifyStatus>("get_classify_status"),
  classifySummary: () => invoke<ClassifySummary>("get_classify_summary"),
  classifierSettings: () => invoke<ClassifierSettings>("get_classifier_settings"),
  setClassifierSettings: (settings: ClassifierSettings) => invoke<ClassifierSettings>("set_classifier_settings", { settings }),
  blueprintDefaults: () => invoke<BlueprintDefaults>("get_blueprint_defaults"),
  blueprint: () => invoke<Blueprint>("get_blueprint"),
  setBlueprint: (blueprint: Blueprint) => invoke<void>("set_blueprint", { blueprint }),
  previewBlueprint: (blueprint: Blueprint) => invoke<BlueprintPreview>("preview_blueprint", { blueprint }),
  renderTemplate: (template: string, fileId?: number | null) =>
    invoke<TemplateExample>("render_template_example", { template, fileId: fileId ?? null }),
  resetClassification: (scope: ResetScope) => invoke<number>("reset_classification", { scope }),
  ollamaModels: (url: string) => invoke<string[]>("list_ollama_models", { url }),

  // Dry run, copy & undo
  migrationOptions: () => invoke<MigrationOptions>("get_migration_options"),
  planMigration: (options: MigrationOptions) => invoke<PlanSummary>("plan_migration", { options }),
  planSummary: (runId: number) => invoke<PlanSummary>("get_plan_summary", { runId }),
  migrationRuns: () => invoke<RunRow[]>("list_migration_runs"),
  migrationItems: (filter: ItemFilter) => invoke<ItemPage>("list_migration_items", { filter }),
  startMigration: (runId: number) => invoke<void>("start_migration", { runId }),
  rollbackMigration: (runId: number) => invoke<void>("rollback_migration", { runId }),
  pauseMigration: () => invoke<void>("pause_migration"),
  resumeMigration: () => invoke<void>("resume_migration"),
  cancelMigration: () => invoke<void>("cancel_migration"),
  migrationStatus: () => invoke<MigrateStatus>("get_migration_status"),
  exportMigrationCsv: (runId: number, path: string) => invoke<number>("export_migration_csv", { runId, path }),
  deleteMigrationRun: (runId: number) => invoke<void>("delete_migration_run", { runId }),
};

/** Opens Explorer with the item selected. */
export function revealInExplorer(path: string): Promise<void> {
  return revealItemInDir(path);
}

/** Native folder picker. Returns null when the user cancels. */
export async function pickFolder(title: string): Promise<string | null> {
  const selected = await open({ directory: true, multiple: false, title });
  return typeof selected === "string" ? selected : null;
}

/** Native save dialog for the duplicate report. Returns null when cancelled. */
export async function pickCsvTarget(defaultName: string, title = "Duplikat-Bericht speichern"): Promise<string | null> {
  const selected = await save({
    title,
    defaultPath: defaultName,
    filters: [{ name: "CSV", extensions: ["csv"] }],
  });
  return selected ?? null;
}
