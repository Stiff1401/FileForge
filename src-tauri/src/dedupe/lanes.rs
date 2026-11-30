//! Splits hash work by physical volume so several drives are read at the
//! same time, each with a thread count that suits it: spinning disks get few
//! threads (parallel reads make the head seek back and forth), SSDs a few
//! more. The total stays capped by the CPU count, so running drives in
//! parallel does not raise CPU or memory use beyond the old single pool.

use std::collections::HashMap;

use crate::db::duplicates::Candidate;
use crate::volumes::VolumeKind;

/// Which hash stage the plan is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Work {
    /// Two small reads per file (head + tail).
    Partial,
    /// Whole-file sequential reads.
    Full,
}

/// Anything with a file path that can be scheduled on a lane.
pub trait LanePath {
    fn lane_path(&self) -> &str;
}

impl LanePath for Candidate {
    fn lane_path(&self) -> &str {
        &self.path
    }
}

impl LanePath for crate::db::classify::WorkItem {
    fn lane_path(&self) -> &str {
        &self.path
    }
}

#[derive(Debug)]
pub struct Lane<'a, T = Candidate> {
    /// `H:`, `\\server\share` or `/`.
    pub volume: String,
    pub kind: VolumeKind,
    pub threads: usize,
    pub files: Vec<&'a T>,
}

/// `D:\x\y` → `D:`, `\\server\share\x` → `\\server\share` (lower-case),
/// anything else → `/` (one lane on POSIX systems).
pub fn volume_key(path: &str) -> String {
    if let Some(rest) = path.strip_prefix("\\\\") {
        let mut parts = rest.split('\\').filter(|p| !p.is_empty());
        let server = parts.next().unwrap_or("");
        let share = parts.next().unwrap_or("");
        return format!("\\\\{server}\\{share}").to_lowercase();
    }
    let b = path.as_bytes();
    if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
        return format!("{}:", (b[0] as char).to_ascii_uppercase());
    }
    "/".into()
}

fn threads_for(kind: VolumeKind, work: Work) -> usize {
    match (kind, work) {
        (VolumeKind::Ssd, Work::Partial) => 4,
        (VolumeKind::Ssd, Work::Full) => 2,
        // HDDs, USB disks and network shares whose type is unknown.
        (_, Work::Partial) => 2,
        (_, Work::Full) => 1,
    }
}

/// Groups `todo` by volume (keeping the path order inside each lane, which is
/// roughly the on-disk order) and assigns threads, at most `cap` in total.
/// `kinds` maps volume keys (`H:`) to their detected type.
pub fn plan<'a, T: LanePath>(todo: &'a [T], kinds: &HashMap<String, VolumeKind>, work: Work, cap: usize) -> Vec<Lane<'a, T>> {
    let mut lanes: Vec<Lane<'a, T>> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    for c in todo {
        let key = volume_key(c.lane_path());
        let i = *index.entry(key.clone()).or_insert_with(|| {
            let kind = kinds.get(&key).copied().unwrap_or(VolumeKind::Unknown);
            lanes.push(Lane { volume: key, kind, threads: 0, files: Vec::new() });
            lanes.len() - 1
        });
        lanes[i].files.push(c);
    }
    // Every lane gets at least one thread; the rest is shared up to `cap`.
    let cap = cap.max(lanes.len());
    let mut budget = cap;
    for lane in &mut lanes {
        lane.threads = 1;
        budget -= 1;
    }
    let mut grew = true;
    while budget > 0 && grew {
        grew = false;
        for lane in &mut lanes {
            if budget > 0 && lane.threads < threads_for(lane.kind, work).min(lane.files.len()) {
                lane.threads += 1;
                budget -= 1;
                grew = true;
            }
        }
    }
    lanes
}

/// Volume key → type, from the volumes sysinfo reports.
pub fn detect_kinds() -> HashMap<String, VolumeKind> {
    crate::volumes::list_volumes()
        .into_iter()
        .map(|v| (volume_key(&v.mount_point), v.kind))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cand(id: i64, path: &str) -> Candidate {
        Candidate { id, path: path.into(), size: 1 }
    }

    #[test]
    fn keys() {
        assert_eq!(volume_key("h:\\Bilder\\a.jpg"), "H:");
        assert_eq!(volume_key("\\\\NAS\\BackUp1\\x\\y"), "\\\\nas\\backup1");
        assert_eq!(volume_key("/usr/share/x"), "/");
    }

    #[test]
    fn plans_one_lane_per_drive_within_cap() {
        let todo: Vec<Candidate> = (0..10)
            .map(|i| cand(i, if i % 2 == 0 { "H:\\a" } else { "C:\\b" }))
            .chain([cand(99, "\\\\nas\\share\\c")])
            .collect();
        let kinds = HashMap::from([("C:".to_string(), VolumeKind::Ssd), ("H:".to_string(), VolumeKind::Hdd)]);

        let full = plan(&todo, &kinds, Work::Full, 8);
        let t: HashMap<&str, usize> = full.iter().map(|l| (l.volume.as_str(), l.threads)).collect();
        assert_eq!(t["H:"], 1);
        assert_eq!(t["C:"], 2);
        assert_eq!(t["\\\\nas\\share"], 1); // one file → one thread
        assert_eq!(full.iter().map(|l| l.files.len()).sum::<usize>(), 11);

        let partial = plan(&todo, &kinds, Work::Partial, 4);
        assert!(partial.iter().map(|l| l.threads).sum::<usize>() <= 4);
        assert!(partial.iter().all(|l| l.threads >= 1));
    }
}
