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
