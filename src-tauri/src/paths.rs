//! Path normalization and safety checks for scan roots.
//!
//! Roots are stored in a canonical textual form so that duplicates and
//! overlapping roots can be detected reliably:
//!
//! * Windows drive paths: `D:\Backups\Fotos` (upper-case drive letter, `\`
//!   separators, no trailing separator except for the drive root `D:\`).
//! * UNC paths: `\\server\share\folder` (server and share are mandatory).
//! * Extended-length prefixes (`\\?\D:\…`, `\\?\UNC\server\share\…`) are
//!   accepted on input and stripped for storage; [`to_os_path`] re-adds the
//!   prefix when a path is too long for the classic Win32 APIs.
//! * POSIX paths (`/mnt/backup`) for the optional cross-platform build.
//!
//! Nothing in here touches the filesystem and nothing panics on odd input.

use serde::Serialize;

use crate::error::{AppError, AppResult};

/// Characters Windows does not allow inside a path component.
const WINDOWS_INVALID_CHARS: &[char] = &['<', '>', ':', '"', '|', '?', '*'];

/// Classic Win32 MAX_PATH minus headroom for file names below the root.
const LONG_PATH_THRESHOLD: usize = 240;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum PathKind {
    /// Local drive path such as `D:\` (NTFS, exFAT, …).
    Local,
    /// Network share such as `\\192.168.178.50\BackUp1`.
    Unc,
    /// Absolute POSIX path (non-Windows builds).
    Posix,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NormalizedPath {
    pub path: String,
    pub kind: PathKind,
}

fn invalid(msg: impl Into<String>) -> AppError {
    AppError::InvalidPath(msg.into())
}

/// Normalizes user input (typed, pasted or picked) into the canonical form.
pub fn normalize_root_path(input: &str) -> AppResult<NormalizedPath> {
    let trimmed = input.trim().trim_matches('"').trim();
    if trimmed.is_empty() {
        return Err(invalid("Bitte einen Pfad angeben."));
    }
    if trimmed.chars().any(|c| c == '\0') {
        return Err(invalid("Der Pfad enthält ungültige Steuerzeichen."));
    }

    if looks_like_windows(trimmed) {
        normalize_windows(&trimmed.replace('/', "\\"))
    } else if trimmed.starts_with('/') {
        normalize_posix(trimmed)
    } else {
        Err(invalid(
            "Bitte einen absoluten Pfad angeben, z. B. D:\\ oder \\\\server\\freigabe.",
        ))
    }
}

fn looks_like_windows(s: &str) -> bool {
    let b = s.as_bytes();
    let drive = b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':';
    let unc = s.starts_with("\\\\") || s.starts_with("//");
    drive || unc || s.contains('\\')
}

fn normalize_windows(s: &str) -> AppResult<NormalizedPath> {
    // Strip extended-length / device prefixes.
    let s = if let Some(rest) = strip_prefix_ci(s, "\\\\?\\UNC\\") {
        format!("\\\\{rest}")
    } else if let Some(rest) = s.strip_prefix("\\\\?\\") {
        rest.to_string()
    } else if s.starts_with("\\\\.\\") {
        return Err(invalid(
            "Gerätepfade (\\\\.\\…) werden nicht unterstützt. Bitte einen Laufwerks- oder Netzwerkpfad angeben.",
        ));
    } else {
        s.to_string()
    };

    if let Some(rest) = s.strip_prefix("\\\\") {
        let parts = split_components(rest)?;
        if parts.len() < 2 {
            return Err(invalid(
                "Netzwerkpfade brauchen Server und Freigabe, z. B. \\\\192.168.178.50\\BackUp1.",
            ));
        }
        for part in &parts {
            check_windows_component(part)?;
        }
        return Ok(NormalizedPath {
            path: format!("\\\\{}", parts.join("\\")),
            kind: PathKind::Unc,
        });
    }

    let b = s.as_bytes();
    if b.len() < 2 || !b[0].is_ascii_alphabetic() || b[1] != b':' {
        return Err(invalid(
            "Bitte einen absoluten Pfad angeben, z. B. D:\\ oder \\\\server\\freigabe.",
        ));
    }
    let drive = (b[0] as char).to_ascii_uppercase();
    let rest = &s[2..];
    if !rest.is_empty() && !rest.starts_with('\\') {
        return Err(invalid(format!(
            "„{s}“ ist ein relativer Laufwerkspfad. Bitte {drive}:\\… angeben."
        )));
    }
    let parts = split_components(rest)?;
    for part in &parts {
        check_windows_component(part)?;
    }
    let path = if parts.is_empty() {
        format!("{drive}:\\")
    } else {
        format!("{drive}:\\{}", parts.join("\\"))
    };
    Ok(NormalizedPath {
        path,
        kind: PathKind::Local,
    })
}

fn normalize_posix(s: &str) -> AppResult<NormalizedPath> {
    let parts: Vec<&str> = s
        .split('/')
        .filter(|p| !p.is_empty() && *p != ".")
        .collect();
    if parts.contains(&"..") {
        return Err(invalid("„..“ ist in Stammpfaden nicht erlaubt."));
    }
    let path = if parts.is_empty() {
        "/".to_string()
    } else {
        format!("/{}", parts.join("/"))
    };
    Ok(NormalizedPath {
        path,
        kind: PathKind::Posix,
    })
}

/// Splits on `\`, dropping empty and `.` components and rejecting `..`.
fn split_components(s: &str) -> AppResult<Vec<&str>> {
    let parts: Vec<&str> = s
        .split('\\')
        .filter(|p| !p.is_empty() && *p != ".")
        .collect();
    if parts.contains(&"..") {
        return Err(invalid("„..“ ist in Stammpfaden nicht erlaubt."));
    }
    Ok(parts)
}

fn check_windows_component(part: &str) -> AppResult<()> {
    if let Some(c) = part
        .chars()
        .find(|c| WINDOWS_INVALID_CHARS.contains(c) || (*c as u32) < 32)
    {
        let shown = if (c as u32) < 32 {
            format!("Steuerzeichen U+{:04X}", c as u32)
        } else {
            format!("„{c}“")
        };
        return Err(invalid(format!(
            "Der Ordnername „{part}“ enthält das ungültige Zeichen {shown}."
        )));
    }
    if part.ends_with(' ') || part.ends_with('.') {
        return Err(invalid(format!(
            "Der Ordnername „{part}“ endet mit Leerzeichen oder Punkt. Windows kann solche Ordner nicht zuverlässig öffnen."
        )));
    }
    Ok(())
}

fn strip_prefix_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    if s.len() >= prefix.len() && s.is_char_boundary(prefix.len()) && s[..prefix.len()].eq_ignore_ascii_case(prefix) {
        Some(&s[prefix.len()..])
    } else {
        None
    }
}

fn separator(kind: PathKind) -> char {
    match kind {
        PathKind::Posix => '/',
        _ => '\\',
    }
}

/// Comparison key: Windows paths are case-insensitive, POSIX paths are not.
fn compare_key(p: &NormalizedPath) -> String {
    match p.kind {
        PathKind::Posix => p.path.clone(),
        _ => p.path.to_lowercase(),
    }
}

/// True when `a` and `b` are the same folder or one contains the other.
/// Two roots that overlap would index the same files twice (or copy the
/// target vault into itself), so the roots layer rejects them.
pub fn paths_overlap(a: &NormalizedPath, b: &NormalizedPath) -> bool {
    if (a.kind == PathKind::Posix) != (b.kind == PathKind::Posix) {
        return false;
    }
    let ka = compare_key(a);
    let kb = compare_key(b);
    is_same_or_ancestor(&ka, &kb, separator(a.kind)) || is_same_or_ancestor(&kb, &ka, separator(a.kind))
}

fn is_same_or_ancestor(ancestor: &str, path: &str, sep: char) -> bool {
    if ancestor == path {
        return true;
    }
    let prefix = if ancestor.ends_with(sep) {
        ancestor.to_string()
    } else {
        format!("{ancestor}{sep}")
    };
    path.starts_with(&prefix)
}

/// Returns the path to hand to `std::fs`. On Windows, long paths get the
/// extended-length prefix so they are not cut off at MAX_PATH.
pub fn to_os_path(p: &NormalizedPath) -> std::path::PathBuf {
    if cfg!(windows) && p.path.len() > LONG_PATH_THRESHOLD {
        match p.kind {
            PathKind::Unc => return format!("\\\\?\\UNC\\{}", &p.path[2..]).into(),
            PathKind::Local => return format!("\\\\?\\{}", p.path).into(),
            PathKind::Posix => {}
        }
    }
    p.path.clone().into()
}

/// Path handed to the directory walker. On Windows the walk always uses the
/// extended-length form so folders deeper than MAX_PATH are still read.
pub fn walk_path(p: &NormalizedPath) -> std::path::PathBuf {
    if cfg!(windows) {
        match p.kind {
            PathKind::Unc => return format!("\\\\?\\UNC\\{}", &p.path[2..]).into(),
            PathKind::Local => return format!("\\\\?\\{}", p.path).into(),
            PathKind::Posix => {}
        }
    }
    p.path.clone().into()
}

/// OS path for opening an indexed file. On Windows the stored display path
/// gets the extended-length prefix so files deeper than MAX_PATH open too.
pub fn open_path(stored: &str) -> std::path::PathBuf {
    if cfg!(windows) {
        if let Some(rest) = stored.strip_prefix("\\\\") {
            return format!("\\\\?\\UNC\\{rest}").into();
        }
        let b = stored.as_bytes();
        if b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\' {
            return format!("\\\\?\\{stored}").into();
        }
    }
    stored.into()
}

/// Inverse of [`walk_path`]: turns a path produced by the walker back into
/// the display/storage form (`\\?\UNC\s\x` → `\\s\x`, `\\?\D:\x` → `D:\x`).
/// Invalid UTF-16 in Windows file names is replaced with U+FFFD instead of
/// panicking.
pub fn display_path(os: &std::path::Path) -> String {
    let s = os.to_string_lossy();
    if let Some(rest) = strip_prefix_ci(&s, "\\\\?\\UNC\\") {
        format!("\\\\{rest}")
    } else if let Some(rest) = s.strip_prefix("\\\\?\\") {
        rest.to_string()
    } else {
        s.into_owned()
    }
}

/// Display name for a root without a label: last folder name, the share
/// name, or the drive itself.
pub fn default_label(p: &NormalizedPath) -> String {
    let sep = separator(p.kind);
    let trimmed = p.path.trim_end_matches(sep);
    let is_drive_root = p.kind == PathKind::Local && trimmed.len() == 2;
    let last = trimmed.rsplit(sep).next().unwrap_or("");
    if last.is_empty() || is_drive_root {
        p.path.clone()
    } else {
        last.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn norm(s: &str) -> NormalizedPath {
        normalize_root_path(s).unwrap_or_else(|e| panic!("{s}: {e}"))
    }

    #[test]
    fn drive_paths() {
        assert_eq!(norm("d:").path, "D:\\");
        assert_eq!(norm("D:\\").path, "D:\\");
        assert_eq!(norm("d:/Backups//Fotos/").path, "D:\\Backups\\Fotos");
        assert_eq!(norm("  \"E:\\Archiv\\.\\2024\\\"  ").path, "E:\\Archiv\\2024");
        assert_eq!(norm("D:\\").kind, PathKind::Local);
    }

    #[test]
    fn unc_paths() {
        let p = norm("\\\\192.168.178.50\\BackUp1\\");
        assert_eq!(p.path, "\\\\192.168.178.50\\BackUp1");
        assert_eq!(p.kind, PathKind::Unc);
        assert_eq!(norm("//nas/share/x").path, "\\\\nas\\share\\x");
        assert!(normalize_root_path("\\\\nas").is_err());
        assert!(normalize_root_path("\\\\nas\\").is_err());
    }

    #[test]
    fn extended_length_prefixes() {
        assert_eq!(norm("\\\\?\\D:\\Daten").path, "D:\\Daten");
        assert_eq!(norm("\\\\?\\UNC\\nas\\share").path, "\\\\nas\\share");
        assert_eq!(norm("\\\\?\\unc\\nas\\share").kind, PathKind::Unc);
        assert!(normalize_root_path("\\\\.\\PhysicalDrive0").is_err());
    }

    #[test]
    fn rejects_bad_input() {
        for bad in [
            "",
            "   ",
            "Backups",
            "C:Backups",
            "D:\\a\\..\\b",
            "D:\\bad|name",
            "D:\\what?",
            "D:\\trailing.",
            "D:\\trailing \\x",
            "D:\\a\u{1}b",
            "/a/../b",
        ] {
            assert!(normalize_root_path(bad).is_err(), "should reject {bad:?}");
        }
    }

    #[test]
    fn posix_paths() {
        assert_eq!(norm("/mnt//backup/").path, "/mnt/backup");
        assert_eq!(norm("/").path, "/");
    }

    #[test]
    fn overlap_detection() {
        let d = norm("D:\\");
        let fotos = norm("d:\\Fotos");
        let fotos2 = norm("D:\\Fotos2");
        let e = norm("E:\\");
        assert!(paths_overlap(&d, &fotos));
        assert!(paths_overlap(&fotos, &d));
        assert!(paths_overlap(&fotos, &norm("D:\\FOTOS")));
        assert!(!paths_overlap(&fotos, &fotos2));
        assert!(!paths_overlap(&d, &e));
        assert!(paths_overlap(&norm("\\\\nas\\share"), &norm("\\\\NAS\\share\\sub")));
        assert!(!paths_overlap(&norm("/mnt/a"), &norm("/mnt/ab")));
        assert!(paths_overlap(&norm("/"), &norm("/mnt")));
    }

    #[test]
    fn display_path_strips_verbatim_prefixes() {
        use std::path::Path;
        assert_eq!(display_path(Path::new("\\\\?\\D:\\Fotos\\a.jpg")), "D:\\Fotos\\a.jpg");
        assert_eq!(display_path(Path::new("\\\\?\\UNC\\nas\\share\\x")), "\\\\nas\\share\\x");
        assert_eq!(display_path(Path::new("/mnt/a")), "/mnt/a");
    }

    #[test]
    fn labels() {
        assert_eq!(default_label(&norm("D:\\")), "D:\\");
        assert_eq!(default_label(&norm("D:\\Backups\\BackUp1")), "BackUp1");
        assert_eq!(default_label(&norm("\\\\nas\\BackUp2")), "BackUp2");
        assert_eq!(default_label(&norm("/")), "/");
    }
}
