//! Read queries for the TreeSize view: scanned roots, folder listings,
//! breadcrumbs, ring/treemap hierarchy, largest files and exclusions.
//! Everything is served from the index; the disk is not touched.

use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::Serialize;

use crate::error::{AppError, AppResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum NodeKind {
    Dir,
    File,
    /// Several small items grouped together (charts only).
    Other,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TreeNode {
    pub id: i64,
    pub kind: NodeKind,
    pub name: String,
    pub path: String,
    pub size_bytes: i64,
    pub file_count: i64,
    pub folder_count: i64,
    pub modified_at: Option<i64>,
    /// Share of the parent folder's size, 0..=100.
    pub percent_of_parent: f64,
    pub extension: Option<String>,
    /// The node or one of its parents is excluded from consolidation.
    pub excluded: bool,
    pub has_children: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DirListing {
    pub dir: TreeNode,
    pub children: Vec<TreeNode>,
    /// Files left out because of the listing limit (smallest first).
    pub hidden_files: i64,
    pub hidden_bytes: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScannedRoot {
    pub root_id: i64,
    pub display_name: String,
    pub path: String,
    pub role: String,
    pub priority: i64,
    /// Id of the root folder in `directories`; `None` until the first scan.
    pub dir_id: Option<i64>,
    pub total_bytes: i64,
    pub file_count: i64,
    pub folder_count: i64,
    pub last_scan_at: Option<i64>,
    pub last_scan_errors: Option<i64>,
    pub last_scan_duration_ms: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Crumb {
    pub id: i64,
    pub name: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChartNode {
    /// Directory or file id; `None` for grouped items.
    pub id: Option<i64>,
    pub kind: NodeKind,
    pub name: String,
    pub path: String,
    pub size_bytes: i64,
    pub file_count: i64,
    pub children: Vec<ChartNode>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LargeFile {
    pub id: i64,
    pub root_id: i64,
    pub root_name: String,
    pub dir_id: i64,
    pub name: String,
    pub path: String,
    pub extension: Option<String>,
    pub size_bytes: i64,
    pub modified_at: Option<i64>,
    pub excluded: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanErrorRow {
    pub path: String,
    pub message: String,
}

// ---------------------------------------------------------------------------
// Exclusions
// ---------------------------------------------------------------------------

/// Loaded once per request; the list is small (user-made exclusions).
pub struct Exclusions(Vec<String>);

impl Exclusions {
    pub fn load(conn: &Connection) -> AppResult<Self> {
        let mut stmt = conn.prepare("SELECT path FROM exclusions")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        Ok(Self(rows.map(|r| r.map(|p| key(&p))).collect::<Result<_, _>>()?))
    }

    /// True if `path` or one of its parents is excluded.
    pub fn covers(&self, path: &str) -> bool {
        if self.0.is_empty() {
            return false;
        }
        let k = key(path);
        self.0.iter().any(|ex| {
            k == *ex || {
                let sep = if ex.starts_with('/') { '/' } else { '\\' };
                let prefix = if ex.ends_with(sep) { ex.clone() } else { format!("{ex}{sep}") };
                k.starts_with(&prefix)
            }
        })
    }
}

/// Windows paths compare case-insensitively.
fn key(path: &str) -> String {
    if path.starts_with('/') {
        path.to_string()
    } else {
        path.to_lowercase()
    }
}

pub fn set_excluded(conn: &Connection, path: &str, is_dir: bool, excluded: bool) -> AppResult<()> {
    if excluded {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        conn.execute(
            "INSERT INTO exclusions (path, is_dir, created_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(path) DO UPDATE SET is_dir = excluded.is_dir",
            params![path, is_dir as i64, now],
        )?;
    } else {
        conn.execute("DELETE FROM exclusions WHERE path = ?1", [path])?;
    }
    Ok(())
}

pub fn list_exclusions(conn: &Connection) -> AppResult<Vec<String>> {
    let mut stmt = conn.prepare("SELECT path FROM exclusions ORDER BY path")?;
    let rows = stmt.query_map([], |r| r.get(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

// ---------------------------------------------------------------------------
// Roots and folders
// ---------------------------------------------------------------------------

pub fn scanned_roots(conn: &Connection) -> AppResult<Vec<ScannedRoot>> {
    let mut stmt = conn.prepare(
        "SELECT r.id, COALESCE(r.label, ''), r.path, r.role, r.priority,
                d.id, COALESCE(d.total_size_bytes, 0), COALESCE(d.file_count, 0), COALESCE(d.folder_count, 0),
                r.last_scan_at, r.last_scan_errors, r.last_scan_duration_ms
         FROM roots r
         LEFT JOIN directories d ON d.root_id = r.id AND d.parent_id IS NULL
         ORDER BY CASE r.role WHEN 'SOURCE' THEN 0 ELSE 1 END, r.priority, r.id",
    )?;
    let rows = stmt.query_map([], |r| {
        let label: String = r.get(1)?;
        let path: String = r.get(2)?;
        let display_name = if label.is_empty() {
            crate::paths::normalize_root_path(&path)
                .map(|n| crate::paths::default_label(&n))
                .unwrap_or_else(|_| path.clone())
        } else {
            label
        };
        Ok(ScannedRoot {
            root_id: r.get(0)?,
            display_name,
            path,
            role: r.get(3)?,
            priority: r.get(4)?,
            dir_id: r.get(5)?,
            total_bytes: r.get(6)?,
            file_count: r.get(7)?,
            folder_count: r.get(8)?,
            last_scan_at: r.get(9)?,
            last_scan_errors: r.get(10)?,
            last_scan_duration_ms: r.get(11)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

const DIR_COLUMNS: &str = "d.id, d.name, d.path, d.total_size_bytes, d.file_count, d.folder_count, d.modified_at,
     EXISTS(SELECT 1 FROM directories c WHERE c.parent_id = d.id) OR EXISTS(SELECT 1 FROM files f WHERE f.dir_id = d.id)";

fn dir_node(r: &Row<'_>, parent_size: i64, ex: &Exclusions) -> rusqlite::Result<TreeNode> {
    let path: String = r.get(2)?;
    let size: i64 = r.get(3)?;
    Ok(TreeNode {
        id: r.get(0)?,
        kind: NodeKind::Dir,
        name: r.get(1)?,
        excluded: ex.covers(&path),
        path,
        size_bytes: size,
        file_count: r.get(4)?,
        folder_count: r.get(5)?,
        modified_at: r.get(6)?,
        percent_of_parent: pct(size, parent_size),
        extension: None,
        has_children: r.get(7)?,
    })
}

fn pct(part: i64, whole: i64) -> f64 {
    if whole <= 0 {
        0.0
    } else {
        (part as f64 / whole as f64 * 100.0).clamp(0.0, 100.0)
    }
}

fn get_dir(conn: &Connection, dir_id: i64, ex: &Exclusions) -> AppResult<(TreeNode, Option<i64>)> {
    let row = conn
        .query_row(
            &format!(
                "SELECT {DIR_COLUMNS}, d.parent_id, COALESCE(p.total_size_bytes, d.total_size_bytes)
                 FROM directories d LEFT JOIN directories p ON p.id = d.parent_id
                 WHERE d.id = ?1"
            ),
            [dir_id],
            |r| {
                let parent_size: i64 = r.get(9)?;
                Ok((dir_node(r, parent_size, ex)?, r.get::<_, Option<i64>>(8)?))
            },
        )
        .optional()?;
    row.ok_or_else(|| AppError::NotFound(format!("Ordner #{dir_id} ist nicht im Index. Bitte neu scannen.")))
}

/// Sub-folders (all) and files (largest `file_limit`) of a folder, sorted by
/// size descending.
pub fn list_children(conn: &Connection, dir_id: i64, file_limit: usize) -> AppResult<DirListing> {
    let ex = Exclusions::load(conn)?;
    let (dir, _) = get_dir(conn, dir_id, &ex)?;
    let parent_size = dir.size_bytes;
    let mut children: Vec<TreeNode> = {
        let mut stmt = conn.prepare(&format!(
            "SELECT {DIR_COLUMNS} FROM directories d WHERE d.parent_id = ?1 ORDER BY d.total_size_bytes DESC, d.name"
        ))?;
        let rows = stmt.query_map([dir_id], |r| dir_node(r, parent_size, &ex))?;
        rows.collect::<Result<_, _>>()?
    };

    let mut stmt = conn.prepare(
        "SELECT id, filename, path, size_bytes, modified_at, extension FROM files
         WHERE dir_id = ?1 ORDER BY size_bytes DESC, filename LIMIT ?2",
    )?;
    let files = stmt.query_map(params![dir_id, file_limit as i64], |r| {
        let path: String = r.get(2)?;
        let size: i64 = r.get(3)?;
        Ok(TreeNode {
            id: r.get(0)?,
            kind: NodeKind::File,
            name: r.get(1)?,
            excluded: ex.covers(&path),
            path,
            size_bytes: size,
            file_count: 1,
            folder_count: 0,
            modified_at: r.get(4)?,
            percent_of_parent: pct(size, parent_size),
            extension: r.get(5)?,
            has_children: false,
        })
    })?;
    let mut shown_files = 0i64;
    let mut shown_bytes = 0i64;
    for f in files {
        let f = f?;
        shown_files += 1;
        shown_bytes += f.size_bytes;
        children.push(f);
    }
    children.sort_by(|a, b| b.size_bytes.cmp(&a.size_bytes).then_with(|| a.name.cmp(&b.name)));

    let (all_files, all_bytes): (i64, i64) = conn.query_row(
        "SELECT COUNT(*), COALESCE(SUM(size_bytes), 0) FROM files WHERE dir_id = ?1",
        [dir_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;

    Ok(DirListing {
        dir,
        children,
        hidden_files: all_files - shown_files,
        hidden_bytes: all_bytes - shown_bytes,
    })
}

/// Root-to-folder path for breadcrumbs (root first).
pub fn ancestors(conn: &Connection, dir_id: i64) -> AppResult<Vec<Crumb>> {
    let mut stmt = conn.prepare(
        "WITH RECURSIVE chain(id, parent_id, name, path, lvl) AS (
             SELECT id, parent_id, name, path, 0 FROM directories WHERE id = ?1
             UNION ALL
             SELECT d.id, d.parent_id, d.name, d.path, chain.lvl + 1
             FROM directories d JOIN chain ON d.id = chain.parent_id
         )
         SELECT id, name, path FROM chain ORDER BY lvl DESC",
    )?;
    let rows = stmt.query_map([dir_id], |r| Ok(Crumb { id: r.get(0)?, name: r.get(1)?, path: r.get(2)? }))?;
    let crumbs: Vec<Crumb> = rows.collect::<Result<_, _>>()?;
    if crumbs.is_empty() {
        return Err(AppError::NotFound(format!("Ordner #{dir_id} ist nicht im Index.")));
    }
    Ok(crumbs)
}

/// Directory id for a path inside the index (used to jump from a file to its
/// folder).
pub fn dir_of_file(conn: &Connection, file_id: i64) -> AppResult<i64> {
    conn.query_row("SELECT dir_id FROM files WHERE id = ?1", [file_id], |r| r.get(0))
        .optional()?
        .ok_or_else(|| AppError::NotFound(format!("Datei #{file_id} ist nicht im Index.")))
}

// ---------------------------------------------------------------------------
// Ring chart / treemap hierarchy
// ---------------------------------------------------------------------------

pub struct ChartLimits {
    /// Levels below the focus folder.
    pub depth: usize,
    /// Max items per folder before the rest is grouped.
    pub max_children: usize,
    /// Items smaller than this share of the focus folder are grouped.
    pub min_fraction: f64,
}

impl Default for ChartLimits {
    fn default() -> Self {
        Self {
            depth: 4,
            max_children: 60,
            min_fraction: 0.002,
        }
    }
}

struct Item {
    id: i64,
    kind: NodeKind,
    name: String,
    path: String,
    size: i64,
    files: i64,
}

/// Nested hierarchy below `dir_id` for the ring chart and treemap. Small
/// items are combined into one "Kleinere Objekte" node per folder so the
/// payload stays small even for huge folders.
pub fn chart(conn: &Connection, dir_id: i64, limits: &ChartLimits) -> AppResult<ChartNode> {
    let ex = Exclusions::load(conn)?;
    let (dir, _) = get_dir(conn, dir_id, &ex)?;
    let threshold = ((dir.size_bytes as f64) * limits.min_fraction).max(1.0) as i64;
    let mut dir_stmt = conn.prepare(
        "SELECT id, name, path, total_size_bytes, file_count FROM directories
         WHERE parent_id = ?1 ORDER BY total_size_bytes DESC LIMIT ?2",
    )?;
    let mut file_stmt = conn.prepare(
        "SELECT id, filename, path, size_bytes FROM files
         WHERE dir_id = ?1 ORDER BY size_bytes DESC LIMIT ?2",
    )?;
    let mut sum_stmt = conn.prepare(
        "SELECT (SELECT COUNT(*) FROM directories WHERE parent_id = ?1),
                (SELECT COUNT(*) FROM files WHERE dir_id = ?1)",
    )?;

    let mut ctx = ChartCtx {
        threshold,
        limits,
        dir_stmt: &mut dir_stmt,
        file_stmt: &mut file_stmt,
        sum_stmt: &mut sum_stmt,
    };
    let root = Item {
        id: dir.id,
        kind: NodeKind::Dir,
        name: dir.name,
        path: dir.path,
        size: dir.size_bytes,
        files: dir.file_count,
    };
    ctx.build(root, 0)
}

struct ChartCtx<'a, 'c> {
    threshold: i64,
    limits: &'a ChartLimits,
    dir_stmt: &'a mut rusqlite::Statement<'c>,
    file_stmt: &'a mut rusqlite::Statement<'c>,
    sum_stmt: &'a mut rusqlite::Statement<'c>,
}

impl ChartCtx<'_, '_> {
    fn build(&mut self, dir: Item, level: usize) -> AppResult<ChartNode> {
        let mut node = ChartNode {
            id: Some(dir.id),
            kind: NodeKind::Dir,
            name: dir.name,
            path: dir.path,
            size_bytes: dir.size,
            file_count: dir.files,
            children: Vec::new(),
        };
        if level >= self.limits.depth || dir.size < self.threshold {
            return Ok(node);
        }
        let take = (self.limits.max_children + 1) as i64;
        let mut items: Vec<Item> = self
            .dir_stmt
            .query_map(params![dir.id, take], |r| {
                Ok(Item { id: r.get(0)?, kind: NodeKind::Dir, name: r.get(1)?, path: r.get(2)?, size: r.get(3)?, files: r.get(4)? })
            })?
            .collect::<Result<_, _>>()?;
        items.extend(
            self.file_stmt
                .query_map(params![dir.id, take], |r| {
                    Ok(Item { id: r.get(0)?, kind: NodeKind::File, name: r.get(1)?, path: r.get(2)?, size: r.get(3)?, files: 1 })
                })?
                .collect::<Result<Vec<_>, _>>()?,
        );
        let (dir_total, file_total): (i64, i64) = self.sum_stmt.query_row([dir.id], |r| Ok((r.get(0)?, r.get(1)?)))?;
        items.sort_by_key(|i| std::cmp::Reverse(i.size));

        let mut shown_size = 0i64;
        let mut shown_count = 0i64;
        for item in items.into_iter().take(self.limits.max_children) {
            if item.size < self.threshold || item.size == 0 {
                break;
            }
            shown_size += item.size;
            shown_count += 1;
            let child = match item.kind {
                NodeKind::Dir => self.build(item, level + 1)?,
                _ => ChartNode {
                    id: Some(item.id),
                    kind: NodeKind::File,
                    name: item.name,
                    path: item.path,
                    size_bytes: item.size,
                    file_count: 1,
                    children: Vec::new(),
                },
            };
            node.children.push(child);
        }
        let rest_size = dir.size - shown_size;
        let rest_count = dir_total + file_total - shown_count;
        if rest_size > 0 && rest_count > 0 {
            node.children.push(ChartNode {
                id: None,
                kind: NodeKind::Other,
                name: format!("{rest_count} kleinere Objekte"),
                path: node.path.clone(),
                size_bytes: rest_size,
                file_count: 0,
                children: Vec::new(),
            });
        }
        Ok(node)
    }
}

// ---------------------------------------------------------------------------
// Largest files and scan errors
// ---------------------------------------------------------------------------

pub fn largest_files(conn: &Connection, root_id: Option<i64>, under_dir: Option<i64>, limit: usize) -> AppResult<Vec<LargeFile>> {
    let ex = Exclusions::load(conn)?;
    // Folder filter by path prefix keeps the query on the size index.
    let prefix: Option<String> = match under_dir {
        Some(id) => Some(conn.query_row("SELECT path FROM directories WHERE id = ?1", [id], |r| r.get(0))?),
        None => None,
    };
    let like = prefix.map(|p| {
        let sep = if p.starts_with('/') { "/" } else { "\\" };
        let base = p.trim_end_matches(['\\', '/']);
        let escaped = base.replace('!', "!!").replace('%', "!%").replace('_', "!_");
        format!("{escaped}{sep}%")
    });
    let mut stmt = conn.prepare(
        "SELECT f.id, f.root_id, COALESCE(r.label, r.path), f.dir_id, f.filename, f.path, f.extension, f.size_bytes, f.modified_at
         FROM files f JOIN roots r ON r.id = f.root_id
         WHERE (?1 IS NULL OR f.root_id = ?1)
           AND (?2 IS NULL OR f.path LIKE ?2 ESCAPE '!')
         ORDER BY f.size_bytes DESC
         LIMIT ?3",
    )?;
    let rows = stmt.query_map(params![root_id, like, limit as i64], |r| {
        let path: String = r.get(5)?;
        Ok(LargeFile {
            id: r.get(0)?,
            root_id: r.get(1)?,
            root_name: r.get(2)?,
            dir_id: r.get(3)?,
            name: r.get(4)?,
            excluded: ex.covers(&path),
            path,
            extension: r.get(6)?,
            size_bytes: r.get(7)?,
            modified_at: r.get(8)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn scan_errors(conn: &Connection, root_id: i64, limit: usize) -> AppResult<Vec<ScanErrorRow>> {
    let mut stmt = conn.prepare("SELECT path, message FROM scan_errors WHERE root_id = ?1 ORDER BY id LIMIT ?2")?;
    let rows = stmt.query_map(params![root_id, limit as i64], |r| Ok(ScanErrorRow { path: r.get(0)?, message: r.get(1)? }))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{roots, Database};
    use crate::scan::store::replace_root_index;
    use crate::scan::walker::{aggregate, DirRecord, FileRecord, WalkResult};

    fn dir(path: &str, name: &str, parent: Option<usize>, depth: usize) -> DirRecord {
        DirRecord { path: path.into(), name: name.into(), parent, depth, total_size: 0, file_count: 0, folder_count: 0, modified: None }
    }
    fn file(d: usize, path: &str, size: u64) -> FileRecord {
        let name = path.rsplit('\\').next().unwrap().to_string();
        FileRecord { dir: d, path: path.into(), filename: name, extension: None, size, modified: Some(1), created: None }
    }

    /// D:\R (root) with Fotos (900 B in 2 files), Docs (90 B), and 10 B loose file.
    fn setup(c: &mut Connection) -> AppResult<i64> {
        let root = roots::add_source(c, "D:\\R", None)?;
        let mut r = WalkResult {
            dirs: vec![dir("D:\\R", "R", None, 0), dir("D:\\R\\Fotos", "Fotos", Some(0), 1), dir("D:\\R\\Docs", "Docs", Some(0), 1)],
            files: vec![
                file(1, "D:\\R\\Fotos\\a.jpg", 600),
                file(1, "D:\\R\\Fotos\\b.jpg", 300),
                file(2, "D:\\R\\Docs\\c.pdf", 90),
                file(0, "D:\\R\\loose.txt", 10),
            ],
            errors: vec![],
            error_count: 0,
            total_bytes: 1000,
        };
        aggregate(&mut r);
        replace_root_index(c, root.id, &r, 1, |_| {})?;
        Ok(root.id)
    }

    #[test]
    fn listing_breadcrumbs_and_roots() {
        let db = Database::open_in_memory().unwrap();
        db.with_conn(|c| {
            setup(c)?;
            let roots = scanned_roots(c)?;
            assert_eq!(roots.len(), 1);
            let root_dir = roots[0].dir_id.expect("root dir");
            assert_eq!(roots[0].total_bytes, 1000);
            assert_eq!(roots[0].display_name, "R");

            let l = list_children(c, root_dir, 100)?;
            let names: Vec<_> = l.children.iter().map(|n| (n.name.as_str(), n.kind)).collect();
            assert_eq!(names, [("Fotos", NodeKind::Dir), ("Docs", NodeKind::Dir), ("loose.txt", NodeKind::File)]);
            assert!((l.children[0].percent_of_parent - 90.0).abs() < 1e-9);
            assert!(l.children[0].has_children);

            let fotos = l.children[0].id;
            let limited = list_children(c, fotos, 1)?;
            assert_eq!(limited.children.len(), 1);
            assert_eq!((limited.hidden_files, limited.hidden_bytes), (1, 300));

            let crumbs = ancestors(c, fotos)?;
            assert_eq!(crumbs.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["R", "Fotos"]);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn chart_groups_small_items() {
        let db = Database::open_in_memory().unwrap();
        db.with_conn(|c| {
            setup(c)?;
            let root_dir = scanned_roots(c)?[0].dir_id.unwrap();
            let full = chart(c, root_dir, &ChartLimits::default())?;
            assert_eq!(full.size_bytes, 1000);
            assert_eq!(full.children.len(), 3);
            assert_eq!(full.children[0].children.len(), 2); // a.jpg, b.jpg

            let grouped = chart(c, root_dir, &ChartLimits { depth: 1, max_children: 1, min_fraction: 0.0 })?;
            assert_eq!(grouped.children.len(), 2);
            assert_eq!(grouped.children[1].kind, NodeKind::Other);
            assert_eq!(grouped.children[1].size_bytes, 100);
            assert!(grouped.children[0].children.is_empty()); // depth limit
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn largest_files_and_exclusions() {
        let db = Database::open_in_memory().unwrap();
        db.with_conn(|c| {
            let root_id = setup(c)?;
            let top = largest_files(c, None, None, 2)?;
            assert_eq!(top.iter().map(|f| f.size_bytes).collect::<Vec<_>>(), [600, 300]);
            let root_dir = scanned_roots(c)?[0].dir_id.unwrap();
            let docs = list_children(c, root_dir, 10)?.children[1].id;
            let under = largest_files(c, Some(root_id), Some(docs), 10)?;
            assert_eq!(under.len(), 1);
            assert_eq!(under[0].name, "c.pdf");

            set_excluded(c, "D:\\R\\Fotos", true, true)?;
            let l = list_children(c, root_dir, 10)?;
            assert!(l.children[0].excluded);
            assert!(!l.children[1].excluded);
            let top = largest_files(c, None, None, 1)?;
            assert!(top[0].excluded, "files below an excluded folder are excluded");
            // Prefix must respect folder boundaries.
            set_excluded(c, "D:\\R\\Fotos", true, false)?;
            set_excluded(c, "d:\\r\\fo", true, true)?;
            assert!(!list_children(c, root_dir, 10)?.children[0].excluded);
            assert_eq!(list_exclusions(c)?, ["d:\\r\\fo"]);
            Ok(())
        })
        .unwrap();
    }
}
