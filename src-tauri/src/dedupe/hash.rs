//! File hashing for the duplicate pipeline. Files are only opened for
//! reading; nothing is written.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use sha2::{Digest, Sha256};

/// Bytes read from the start and from the end for the partial hash.
pub const PARTIAL_CHUNK: u64 = 64 * 1024;
const FULL_BUFFER: usize = 1024 * 1024;

#[derive(Debug)]
pub enum HashError {
    Io(std::io::Error),
    /// The file is no longer the size recorded at scan time.
    Changed { expected: u64, actual: u64 },
    /// Cloud placeholder (OneDrive & co. "nur online"): reading it would
    /// start a download, or fails when the sync client is not running.
    CloudOnly,
    Cancelled,
}

impl std::fmt::Display for HashError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HashError::Io(e) => write!(f, "{e}"),
            HashError::Changed { expected, actual } => write!(
                f,
                "Datei hat sich seit dem Scan geändert ({expected} → {actual} Bytes). Bitte neu scannen."
            ),
            HashError::CloudOnly => write!(f, "Nur in der Cloud gespeichert (nicht lokal), übersprungen"),
            HashError::Cancelled => write!(f, "Abgebrochen"),
        }
    }
}

/// ERROR_CLOUD_FILE_PROVIDER_NOT_RUNNING ("Der Clouddateianbieter wird nicht
/// ausgeführt"). Other placeholders are caught by their attributes.
const CLOUD_OS_ERRORS: &[i32] = &[362];

impl From<std::io::Error> for HashError {
    fn from(e: std::io::Error) -> Self {
        if cfg!(windows) && e.raw_os_error().is_some_and(|c| CLOUD_OS_ERRORS.contains(&c)) {
            return HashError::CloudOnly;
        }
        HashError::Io(e)
    }
}

/// True for cloud placeholders whose content is not on the local disk.
#[cfg(windows)]
pub fn is_cloud_placeholder(path: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_OFFLINE: u32 = 0x0000_1000;
    const FILE_ATTRIBUTE_RECALL_ON_OPEN: u32 = 0x0004_0000;
    const FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;
    std::fs::symlink_metadata(path)
        .map(|m| m.file_attributes() & (FILE_ATTRIBUTE_OFFLINE | FILE_ATTRIBUTE_RECALL_ON_OPEN | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS) != 0)
        .unwrap_or(false)
}

#[cfg(not(windows))]
pub fn is_cloud_placeholder(_path: &Path) -> bool {
    false
}

fn open_checked(path: &Path, expected: u64) -> Result<File, HashError> {
    // Checked before opening: opening a placeholder triggers a download.
    if is_cloud_placeholder(path) {
        return Err(HashError::CloudOnly);
    }
    let file = File::open(path)?;
    let actual = file.metadata()?.len();
    if actual != expected {
        return Err(HashError::Changed { expected, actual });
    }
    Ok(file)
}

/// blake3 over the size, the first 64 KB and the last 64 KB. Files up to
/// 128 KB are hashed completely.
pub fn partial_hash(path: &Path, expected_size: u64) -> Result<String, HashError> {
    let mut file = open_checked(path, expected_size)?;
    let mut hasher = blake3::Hasher::new();
    hasher.update(&expected_size.to_le_bytes());

    let head_len = expected_size.min(PARTIAL_CHUNK) as usize;
    let mut buf = vec![0u8; head_len];
    file.read_exact(&mut buf)?;
    hasher.update(&buf);

    if expected_size > PARTIAL_CHUNK {
        let tail_start = expected_size.saturating_sub(PARTIAL_CHUNK).max(PARTIAL_CHUNK);
        let tail_len = (expected_size - tail_start) as usize;
        file.seek(SeekFrom::Start(tail_start))?;
        let mut tail = vec![0u8; tail_len];
        file.read_exact(&mut tail)?;
        hasher.update(&tail);
    }
    Ok(hasher.finalize().to_hex().to_string())
}

/// Streaming SHA-256 of the whole file. Checks `cancel` between buffers and
/// reports read bytes through `on_bytes`.
pub fn full_sha256(path: &Path, expected_size: u64, cancel: &AtomicBool, mut on_bytes: impl FnMut(u64)) -> Result<String, HashError> {
    let mut file = open_checked(path, expected_size)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; FULL_BUFFER];
    let mut total = 0u64;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(HashError::Cancelled);
        }
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total += n as u64;
        on_bytes(n as u64);
    }
    if total != expected_size {
        return Err(HashError::Changed {
            expected: expected_size,
            actual: total,
        });
    }
    Ok(hex::encode(hasher.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, name: &str, data: &[u8]) -> std::path::PathBuf {
        let p = dir.join(name);
        std::fs::write(&p, data).unwrap();
        p
    }

    #[test]
    fn partial_and_full() {
        let dir = tempfile::tempdir().unwrap();
        let big: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
        let mut middle_changed = big.clone();
        middle_changed[150_000] ^= 0xFF;
        let a = write(dir.path(), "a", &big);
        let b = write(dir.path(), "b", &big);
        let c = write(dir.path(), "c", &middle_changed);
        let small = write(dir.path(), "s", b"hello");
        let n = big.len() as u64;

        // Same head/tail → same partial hash, but the full hash tells them apart.
        assert_eq!(partial_hash(&a, n).unwrap(), partial_hash(&c, n).unwrap());
        let no = AtomicBool::new(false);
        let ha = full_sha256(&a, n, &no, |_| {}).unwrap();
        assert_eq!(ha, full_sha256(&b, n, &no, |_| {}).unwrap());
        assert_ne!(ha, full_sha256(&c, n, &no, |_| {}).unwrap());
        assert_eq!(ha.len(), 64);

        assert_eq!(
            full_sha256(&small, 5, &no, |_| {}).unwrap(),
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
        );
        assert!(partial_hash(&small, 5).is_ok());
        // Files between 64 and 128 KB: head and tail do not overlap.
        let mid = write(dir.path(), "m", &big[..100_000]);
        assert!(partial_hash(&mid, 100_000).is_ok());
    }

    #[test]
    fn detects_changes_and_cancel() {
        let dir = tempfile::tempdir().unwrap();
        let p = write(dir.path(), "x", b"12345");
        assert!(matches!(partial_hash(&p, 4), Err(HashError::Changed { .. })));
        assert!(matches!(partial_hash(&dir.path().join("missing"), 1), Err(HashError::Io(_))));
        let yes = AtomicBool::new(true);
        assert!(matches!(full_sha256(&p, 5, &yes, |_| {}), Err(HashError::Cancelled)));
    }
}

#[cfg(test)]
mod bench {
    /// `cargo test hash_throughput -- --ignored --nocapture` (debug) vs `--release`.
    #[test]
    #[ignore]
    fn hash_throughput() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("big.bin");
        let data: Vec<u8> = (0..256u32 * 1024 * 1024 / 4).flat_map(|i| i.to_le_bytes()).collect();
        std::fs::write(&p, &data).unwrap();
        let t = std::time::Instant::now();
        super::full_sha256(&p, data.len() as u64, &std::sync::atomic::AtomicBool::new(false), |_| {}).unwrap();
        let s = t.elapsed().as_secs_f64();
        println!("SHA-256: {:.0} MB/s", data.len() as f64 / s / 1e6);
    }
}
