// Mirrors the serialized Rust types in src-tauri/src (serde camelCase).

export type PathKind = "LOCAL" | "UNC" | "POSIX";
export type RootRole = "SOURCE" | "TARGET";

export interface Root {
  id: number;
  path: string;
  kind: PathKind;
  role: RootRole;
  priority: number;
  label: string | null;
  displayName: string;
}

export type PathStatus = "OK" | "NOT_FOUND" | "NOT_A_DIRECTORY" | "ACCESS_DENIED" | "TIMEOUT" | "ERROR";

export interface PathInspection {
  input: string;
  normalized: string;
  kind: PathKind;
  status: PathStatus;
  message: string | null;
  totalBytes: number | null;
  availableBytes: number | null;
}

export interface Volume {
  name: string;
  mountPoint: string;
  fileSystem: string;
  kind: "SSD" | "HDD" | "UNKNOWN";
  isRemovable: boolean;
  totalBytes: number;
  availableBytes: number;
}

export interface IndexStats {
  totalFiles: number;
  totalBytes: number;
  duplicateFiles: number;
  duplicateBytes: number;
  sourceCount: number;
  hasTarget: boolean;
}

export interface OllamaStatus {
  connected: boolean;
  url: string;
  version: string | null;
}

export interface AppInfo {
  version: string;
  dbPath: string;
  journalMode: string;
  schemaVersion: number;
}

export interface AppError {
  kind: "DATABASE" | "INVALID_PATH" | "VALIDATION" | "NOT_FOUND" | "IO" | "INTERNAL";
  message: string;
}

// ---- Phase 2: scan + TreeSize ----

export type ScanPhase = "WALKING" | "SAVING";

export interface ScanProgress {
  phase: ScanPhase;
  paused: boolean;
  rootId: number;
  rootName: string;
  rootIndex: number;
  rootCount: number;
  filesScanned: number;
  dirsScanned: number;
  bytesScanned: number;
  errors: number;
  currentPath: string;
  elapsedMs: number;
  etaMs: number | null;
  fraction: number | null;
  rowsSaved: number;
}

export interface RootScanSummary {
  rootId: number;
  rootName: string;
  status: "COMPLETED" | "CANCELLED" | "FAILED";
  files: number;
  dirs: number;
  bytes: number;
  errors: number;
  durationMs: number;
  message: string | null;
}

export interface ScanFinished {
  cancelled: boolean;
  roots: RootScanSummary[];
  durationMs: number;
}

export interface ScanStatus {
  running: boolean;
  paused: boolean;
  lastProgress: ScanProgress | null;
}

export type NodeKind = "DIR" | "FILE" | "OTHER";

export interface TreeNode {
  id: number;
  kind: NodeKind;
  name: string;
  path: string;
  sizeBytes: number;
  fileCount: number;
  folderCount: number;
  modifiedAt: number | null;
  percentOfParent: number;
  extension: string | null;
  excluded: boolean;
  hasChildren: boolean;
}

export interface DirListing {
  dir: TreeNode;
  children: TreeNode[];
  hiddenFiles: number;
  hiddenBytes: number;
}

export interface ScannedRoot {
  rootId: number;
  displayName: string;
  path: string;
  role: RootRole;
  priority: number;
  dirId: number | null;
  totalBytes: number;
  fileCount: number;
  folderCount: number;
  lastScanAt: number | null;
  lastScanErrors: number | null;
  lastScanDurationMs: number | null;
}

export interface Crumb {
  id: number;
  name: string;
  path: string;
}

export interface ChartNode {
  id: number | null;
  kind: NodeKind;
  name: string;
  path: string;
  sizeBytes: number;
  fileCount: number;
  children: ChartNode[];
}

export interface LargeFile {
  id: number;
  rootId: number;
  rootName: string;
  dirId: number;
  name: string;
  path: string;
  extension: string | null;
  sizeBytes: number;
  modifiedAt: number | null;
  excluded: boolean;
}

export interface ScanErrorRow {
  path: string;
  message: string;
}

// ---------------------------------------------------------------------------
// Duplicates (Phase 3)
// ---------------------------------------------------------------------------

export type DedupeStage = "SIZE" | "PARTIAL" | "FULL" | "RESOLVE";
export type DuplicateAction = "SKIP" | "QUARANTINE" | "HARDLINK";

export interface DedupeProgress {
  stage: DedupeStage;
  paused: boolean;
  filesDone: number;
  filesTotal: number;
  bytesDone: number;
  bytesTotal: number;
  candidates: number;
  errors: number;
  currentPath: string;
  elapsedMs: number;
  etaMs: number | null;
  bytesPerSec: number;
  resultsVersion: number;
}

export interface HashFailure {
  path: string;
  message: string;
}

export interface DedupeFinished {
  cancelled: boolean;
  failed: string | null;
  finishedAt: number;
  durationMs: number;
  candidates: number;
  partialHashed: number;
  fullHashed: number;
  bytesRead: number;
  groups: number;
  duplicateFiles: number;
  reclaimableBytes: number;
  errorCount: number;
  /** Cloud-only placeholders (OneDrive "nur online"), not read. */
  cloudSkipped?: number;
  errors: HashFailure[];
}

export interface DedupeStatus {
  running: boolean;
  paused: boolean;
  lastProgress: DedupeProgress | null;
}

export interface RootDuplicates {
  rootId: number;
  displayName: string;
  role: RootRole;
  totalFiles: number;
  totalBytes: number;
  duplicateFiles: number;
  duplicateBytes: number;
  hashedFiles: number;
}

export interface DuplicateSummary {
  groups: number;
  duplicateFiles: number;
  reclaimableBytes: number;
  crossRootGroups: number;
  crossRootBytes: number;
  roots: RootDuplicates[];
  action: DuplicateAction;
  lastRun: DedupeFinished | null;
}

export interface DuplicateFile {
  id: number;
  rootId: number;
  rootName: string;
  role: RootRole;
  priority: number;
  path: string;
  modifiedAt: number | null;
  isKeeper: boolean;
  keeperChosenByUser: boolean;
}

export interface DuplicateGroup {
  sha256: string;
  sizeBytes: number;
  fileCount: number;
  rootCount: number;
  wastedBytes: number;
  files: DuplicateFile[];
}

export interface GroupPage {
  total: number;
  groups: DuplicateGroup[];
}

export interface GroupFilter {
  crossRootOnly?: boolean;
  rootId?: number | null;
  search?: string | null;
  minSize?: number;
  offset?: number;
  limit?: number;
}

export interface ResolveResult {
  groups: number;
  duplicateFiles: number;
  reclaimableBytes: number;
}

// ---------------------------------------------------------------------------
// Classification & blueprint (Phase 4)
// ---------------------------------------------------------------------------

export type MediaType = "IMAGE" | "DOCUMENT" | "VIDEO" | "AUDIO" | "APP" | "ARCHIVE" | "OTHER";
export type ResetScope = "ALL" | "DOCUMENTS" | "IMAGES";

export interface ClassifyProgress {
  paused: boolean;
  filesDone: number;
  filesTotal: number;
  images: number;
  documents: number;
  ocrUsed: number;
  ollamaUsed: number;
  errors: number;
  currentPath: string;
  elapsedMs: number;
  etaMs: number | null;
}

export interface ClassifyFailure {
  path: string;
  message: string;
}

export interface ClassifyFinished {
  cancelled: boolean;
  failed: string | null;
  finishedAt: number;
  durationMs: number;
  classified: number;
  images: number;
  documents: number;
  ocrUsed: number;
  ollamaUsed: number;
  cloudSkipped: number;
  errorCount: number;
  errors: ClassifyFailure[];
}

export interface ClassifyStatus {
  running: boolean;
  paused: boolean;
  lastProgress: ClassifyProgress | null;
}

export interface CountBytes {
  key: string;
  files: number;
  bytes: number;
}

export interface ClassifySummary {
  uniqueFiles: number;
  classified: number;
  pending: number;
  byMedia: CountBytes[];
  byOrientation: CountBytes[];
  byCategory: CountBytes[];
  bySource: CountBytes[];
  imagesWithExifDate: number;
  ocrAvailable: boolean;
  lastRun: ClassifyFinished | null;
}

export interface CategoryRule {
  id: string;
  folder: string;
  keywords: string[];
}

export interface OllamaSettings {
  enabled: boolean;
  url: string;
  model: string;
}

export interface ClassifierSettings {
  categories: CategoryRule[];
  ollama: OllamaSettings;
  ocrEnabled: boolean;
}

export interface RouteRule {
  id: string;
  label: string;
  enabled: boolean;
  mediaTypes: MediaType[];
  extensions: string[];
  docCategories: string[];
  folder: string;
  rename: string;
}

export interface Blueprint {
  rules: RouteRule[];
  fallbackFolder: string;
}

export interface Placeholder {
  token: string;
  description: string;
}

export interface BlueprintDefaults {
  blueprint: Blueprint;
  settings: ClassifierSettings;
  placeholders: Placeholder[];
}

export interface FolderPreview {
  folder: string;
  files: number;
  bytes: number;
}

export interface SampleTarget {
  fileId: number;
  sourcePath: string;
  targetPath: string;
  ruleId: string | null;
  renamed: boolean;
}

export interface BlueprintPreview {
  folders: FolderPreview[];
  samples: SampleTarget[];
  totalFiles: number;
  totalBytes: number;
  unclassified: number;
}

export interface TemplateExample {
  sourcePath: string;
  rendered: string;
}

// ---------------------------------------------------------------------------
// Dry run, copy & undo (Phase 5)
// ---------------------------------------------------------------------------

export type ConflictPolicy = "RENAME" | "SKIP";
export type RunStatus = "SIMULATED" | "RUNNING" | "INTERRUPTED" | "COMPLETED" | "FAILED" | "ROLLED_BACK";
export type PlanStatus = "NEW" | "RENAMED" | "CONFLICT" | "DUPLICATE" | "EXCLUDED";
export type ItemStatus = "PENDING" | "DONE" | "SKIPPED" | "ERROR" | "ROLLED_BACK";
export type ItemAction = "COPY" | "HARDLINK" | "SKIP_DUPLICATE" | "SKIP_CONFLICT" | "EXCLUDED";

export interface MigrationOptions {
  conflictPolicy: ConflictPolicy;
  verify: boolean;
}

export interface RunRow {
  id: number;
  createdAt: number;
  startedAt: number | null;
  completedAt: number | null;
  status: RunStatus;
  targetRoot: string;
  conflictPolicy: ConflictPolicy;
  duplicateAction: DuplicateAction;
  verify: boolean;
  totalFiles: number;
  copyFiles: number;
  copyBytes: number;
  copiedFiles: number;
  bytesTransferred: number;
  skippedDuplicates: number;
  duplicateBytes: number;
  errorCount: number;
  message: string | null;
}

export interface CategoryTotal {
  category: string;
  files: number;
  bytes: number;
}

export interface StatusTotal {
  key: string;
  files: number;
  bytes: number;
}

export interface PlanSummary {
  run: RunRow;
  byCategory: CategoryTotal[];
  byPlanStatus: StatusTotal[];
  byStatus: StatusTotal[];
  excludedFiles: number;
  conflicts: number;
  targetFreeBytes: number | null;
  stale: boolean;
  unclassified: number;
  dedupeMissing: boolean;
}

export interface ItemFilter {
  runId: number;
  planStatus?: PlanStatus | null;
  status?: ItemStatus | null;
  search?: string | null;
  offset?: number;
  limit?: number;
}

export interface ItemRow {
  id: number;
  sourcePath: string;
  targetPath: string;
  sizeBytes: number;
  category: string;
  action: ItemAction;
  planStatus: PlanStatus;
  status: ItemStatus;
  message: string | null;
}

export interface ItemPage {
  total: number;
  items: ItemRow[];
}

export type MigrateKind = "COPY" | "ROLLBACK";

export interface MigrateProgress {
  kind: MigrateKind;
  runId: number;
  paused: boolean;
  filesDone: number;
  filesTotal: number;
  bytesDone: number;
  bytesTotal: number;
  bytesPerSec: number;
  errors: number;
  phase: string;
  currentPath: string;
  elapsedMs: number;
  etaMs: number | null;
}

export interface MigrateFinished {
  kind: MigrateKind;
  runId: number;
  status: RunStatus;
  cancelled: boolean;
  failed: string | null;
  filesDone: number;
  bytesDone: number;
  errors: number;
  skipped: number;
  durationMs: number;
}

export interface MigrateStatus {
  running: boolean;
  paused: boolean;
  lastProgress: MigrateProgress | null;
}
