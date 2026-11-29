//! Checks whether a root path is reachable. Network shares can hang for a
//! long time when a server is offline, so the probe runs on a blocking worker
//! thread with a timeout and never stalls the UI.

use std::time::Duration;

use serde::Serialize;

use crate::error::{AppError, AppResult};
use crate::paths::{normalize_root_path, to_os_path, PathKind};

pub const PROBE_TIMEOUT: Duration = Duration::from_secs(6);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PathStatus {
    /// Folder exists and its entries can be listed.
    Ok,
    /// Path does not exist (drive unplugged, share offline, typo).
    NotFound,
    /// Path exists but is a file, not a folder.
    NotADirectory,
    /// Exists, but listing was refused (permissions, locked system folder).
    AccessDenied,
    /// No answer within [`PROBE_TIMEOUT`] (typically an unreachable server).
    Timeout,
    /// Any other I/O error; see `message`.
    Error,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PathInspection {
    pub input: String,
    pub normalized: String,
    pub kind: PathKind,
    pub status: PathStatus,
    pub message: Option<String>,
    /// Size of the volume holding the path (only when `status` is `OK`).
    pub total_bytes: Option<u64>,
    /// Space available to the current user on that volume.
    pub available_bytes: Option<u64>,
}

struct ProbeResult {
    status: PathStatus,
    message: Option<String>,
    space: Option<(u64, u64)>,
}

impl ProbeResult {
    fn fail(status: PathStatus, message: Option<String>) -> Self {
        Self { status, message, space: None }
    }
}

fn probe_blocking(path: std::path::PathBuf) -> ProbeResult {
    use std::io::ErrorKind;
    match std::fs::metadata(&path) {
        Err(e) if e.kind() == ErrorKind::NotFound => ProbeResult::fail(PathStatus::NotFound, None),
        Err(e) if e.kind() == ErrorKind::PermissionDenied => {
            ProbeResult::fail(PathStatus::AccessDenied, Some(e.to_string()))
        }
        Err(e) => ProbeResult::fail(PathStatus::Error, Some(e.to_string())),
        Ok(meta) if !meta.is_dir() => ProbeResult::fail(PathStatus::NotADirectory, None),
        Ok(_) => match std::fs::read_dir(&path) {
            Ok(_) => ProbeResult {
                status: PathStatus::Ok,
                message: None,
                space: fs4::statvfs(&path).ok().map(|s| (s.total_space(), s.available_space())),
            },
            Err(e) if e.kind() == ErrorKind::PermissionDenied => {
                ProbeResult::fail(PathStatus::AccessDenied, Some(e.to_string()))
            }
            Err(e) => ProbeResult::fail(PathStatus::Error, Some(e.to_string())),
        },
    }
}

/// Normalizes `input` and checks reachability. Invalid syntax is returned as
/// an error; reachability problems are reported in `status`.
pub async fn inspect(input: String) -> AppResult<PathInspection> {
    let normalized = normalize_root_path(&input)?;
    let os_path = to_os_path(&normalized);
    let handle = tauri::async_runtime::spawn_blocking(move || probe_blocking(os_path));
    let result = match tokio::time::timeout(PROBE_TIMEOUT, handle).await {
        Ok(Ok(result)) => result,
        Ok(Err(e)) => return Err(AppError::Internal(e.to_string())),
        Err(_) => ProbeResult::fail(
            PathStatus::Timeout,
            Some(format!("Keine Antwort nach {} Sekunden.", PROBE_TIMEOUT.as_secs())),
        ),
    };
    Ok(PathInspection {
        input,
        normalized: normalized.path,
        kind: normalized.kind,
        status: result.status,
        message: result.message,
        total_bytes: result.space.map(|s| s.0),
        available_bytes: result.space.map(|s| s.1),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probes_local_paths() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("f.txt");
        std::fs::write(&file, b"x").unwrap();
        let ok = probe_blocking(dir.path().to_path_buf());
        assert_eq!(ok.status, PathStatus::Ok);
        let (total, avail) = ok.space.expect("volume space");
        assert!(total > 0 && avail <= total);
        assert_eq!(probe_blocking(file).status, PathStatus::NotADirectory);
        assert_eq!(probe_blocking(dir.path().join("missing")).status, PathStatus::NotFound);
    }
}
