//! Lists the mounted volumes of this machine for the drive overview
//! ("Erkannte Laufwerke"), similar to the start screen of disk analyzers.
//! Network shares that are not mapped to a drive letter do not show up here;
//! they are added by typing the UNC path.

use serde::Serialize;
use sysinfo::{DiskKind, Disks};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum VolumeKind {
    Ssd,
    Hdd,
    Unknown,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Volume {
    /// Volume label, e.g. `Archiv` (may be empty).
    pub name: String,
    /// Mount point / drive root, e.g. `D:\`.
    pub mount_point: String,
    pub file_system: String,
    pub kind: VolumeKind,
    pub is_removable: bool,
    pub total_bytes: u64,
    pub available_bytes: u64,
}

/// Pseudo file systems that are never useful as a scan root.
const IGNORED_FILE_SYSTEMS: &[&str] = &[
    "overlay", "tmpfs", "devtmpfs", "squashfs", "proc", "sysfs", "devfs", "autofs", "efivarfs",
];

/// Blocking: sysinfo queries every volume. Call from a worker thread.
pub fn list_volumes() -> Vec<Volume> {
    let disks = Disks::new_with_refreshed_list();
    let mut volumes: Vec<Volume> = disks
        .list()
        .iter()
        .filter(|d| d.total_space() > 0)
        .filter(|d| {
            let fs = d.file_system().to_string_lossy().to_lowercase();
            !IGNORED_FILE_SYSTEMS.contains(&fs.as_str())
        })
        .map(|d| Volume {
            name: d.name().to_string_lossy().trim().to_string(),
            mount_point: d.mount_point().to_string_lossy().to_string(),
            file_system: d.file_system().to_string_lossy().to_string(),
            kind: match d.kind() {
                DiskKind::SSD => VolumeKind::Ssd,
                DiskKind::HDD => VolumeKind::Hdd,
                _ => VolumeKind::Unknown,
            },
            is_removable: d.is_removable(),
            total_bytes: d.total_space(),
            available_bytes: d.available_space(),
        })
        .collect();
    volumes.sort_by(|a, b| a.mount_point.cmp(&b.mount_point));
    volumes.dedup_by(|a, b| a.mount_point == b.mount_point);
    volumes
}

#[cfg(test)]
mod tests {
    #[test]
    fn lists_without_panicking() {
        for v in super::list_volumes() {
            assert!(v.available_bytes <= v.total_bytes);
            assert!(!v.mount_point.is_empty());
        }
    }
}
