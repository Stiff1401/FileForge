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
