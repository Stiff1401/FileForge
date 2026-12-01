//! Persistence for Module D/E: classifier settings, the blueprint, the work
//! list of the classifier, its results, summaries and the blueprint preview.

use std::collections::{BTreeMap, HashMap};

use rusqlite::{params, Connection, Row};
use serde::{Deserialize, Serialize};

use crate::classify::blueprint::{self, Blueprint, FileFacts};
use crate::classify::media::{MediaType, Orientation};
use crate::classify::rules::{self, CategoryRule};
use crate::db::{roots, settings};
use crate::error::{AppError, AppResult};
use crate::ollama::DEFAULT_OLLAMA_URL;

const KEY_SETTINGS: &str = "classifier.settings";
const KEY_BLUEPRINT: &str = "blueprint";
pub const KEY_LAST_RUN: &str = "classifier.last_run";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OllamaSettings {
    pub enabled: bool,
    pub url: String,
    pub model: String,
}

impl Default for OllamaSettings {
    fn default() -> Self {
        Self { enabled: false, url: DEFAULT_OLLAMA_URL.into(), model: "llama3.2".into() }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClassifierSettings {
    pub categories: Vec<CategoryRule>,
    #[serde(default)]
    pub ollama: OllamaSettings,
    /// Windows OCR for PDFs without a text layer.
    #[serde(default)]
    pub ocr_enabled: bool,
}

impl Default for ClassifierSettings {
    fn default() -> Self {
        Self { categories: rules::default_rules(), ollama: OllamaSettings::default(), ocr_enabled: false }
    }
}

pub fn get_settings(conn: &Connection) -> AppResult<ClassifierSettings> {
    Ok(settings::get(conn, KEY_SETTINGS)?
        .and_then(|s| serde_json::from_str::<ClassifierSettings>(&s).ok())
        .map(|mut s| {
            s.categories = rules::normalize_rules(s.categories);
            s
        })
        .unwrap_or_default())
}

pub fn set_settings(conn: &Connection, mut s: ClassifierSettings) -> AppResult<ClassifierSettings> {
    s.categories = rules::normalize_rules(s.categories);
    let url = s.ollama.url.trim().trim_end_matches('/').to_string();
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err(AppError::Validation("Die Ollama-Adresse muss mit http:// oder https:// beginnen.".into()));
    }
    s.ollama.url = url;
    s.ollama.model = s.ollama.model.trim().to_string();
    if s.ollama.enabled && s.ollama.model.is_empty() {
        return Err(AppError::Validation("Bitte ein Ollama-Modell wählen.".into()));
    }
    settings::set(conn, KEY_SETTINGS, &serde_json::to_string(&s).map_err(|e| AppError::Internal(e.to_string()))?)?;
    Ok(s)
}

pub fn get_blueprint(conn: &Connection) -> AppResult<Blueprint> {
    Ok(settings::get(conn, KEY_BLUEPRINT)?
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default())
}

pub fn set_blueprint(conn: &Connection, bp: &Blueprint) -> AppResult<()> {
    blueprint::validate(bp).map_err(AppError::Validation)?;
    settings::set(conn, KEY_BLUEPRINT, &serde_json::to_string(bp).map_err(|e| AppError::Internal(e.to_string()))?)
}

// ---------------------------------------------------------------------------
// Work list and results
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct WorkItem {
    pub id: i64,
    pub path: String,
    pub filename: String,
    pub extension: Option<String>,
    pub size: u64,
}

/// Unique (non-duplicate) files that have not been classified yet.
pub fn pending(conn: &Connection) -> AppResult<Vec<WorkItem>> {
    let mut stmt = conn.prepare(
        "SELECT id, path, filename, extension, size_bytes FROM files
         WHERE classified_at IS NULL AND is_duplicate = 0
         ORDER BY root_id, path",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(WorkItem {
            id: r.get(0)?,
            path: r.get(1)?,
            filename: r.get(2)?,
            extension: r.get(3)?,
            size: r.get::<_, i64>(4)? as u64,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ClassifyResult {
    pub id: i64,
    pub media_type: Option<MediaType>,
    pub orientation: Option<Orientation>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub exif_date: Option<String>,
    pub doc_category: Option<String>,
    pub sender: Option<String>,
    pub doc_date: Option<String>,
    pub suggested_name: Option<String>,
    /// EXTENSION, EXIF, HEADER, RULES, OCR, OLLAMA, FILENAME
    pub source: &'static str,
}

pub fn store_results(conn: &mut Connection, results: &[ClassifyResult]) -> AppResult<()> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let tx = conn.transaction()?;
    {
        let mut stmt = tx.prepare(
            "UPDATE files SET media_type = ?1, orientation = ?2, width = ?3, height = ?4, exif_date = ?5,
                    doc_category = ?6, detected_sender = ?7, doc_date = ?8, suggested_name = ?9,
                    classify_source = ?10, classified_at = ?11
             WHERE id = ?12",
        )?;
        for r in results {
            stmt.execute(params![
                r.media_type.map(MediaType::as_str),
                r.orientation.map(Orientation::as_str),
                r.width,
                r.height,
                r.exif_date,
                r.doc_category,
                r.sender,
                r.doc_date,
                r.suggested_name,
                r.source,
                now,
                r.id
            ])?;
        }
    }
    tx.commit()?;
    Ok(())
}

/// Marks files for re-classification. `scope`: `ALL`, `DOCUMENTS` (after
/// changing keywords or enabling Ollama/OCR) or `IMAGES`.
pub fn reset(conn: &Connection, scope: &str) -> AppResult<u64> {
    let filter = match scope {
        "ALL" => "1 = 1",
        "DOCUMENTS" => "media_type = 'DOCUMENT'",
        "IMAGES" => "media_type = 'IMAGE'",
        _ => return Err(AppError::Validation(format!("Unbekannter Bereich: {scope}"))),
    };
    Ok(conn.execute(&format!("UPDATE files SET classified_at = NULL WHERE classified_at IS NOT NULL AND {filter}"), [])? as u64)
}

// ---------------------------------------------------------------------------
// Summary
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CountBytes {
    pub key: String,
    pub files: i64,
    pub bytes: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClassifySummary {
    /// Unique files (duplicates are not consolidated, so not classified).
    pub unique_files: i64,
    pub classified: i64,
    pub pending: i64,
    pub by_media: Vec<CountBytes>,
    pub by_orientation: Vec<CountBytes>,
    pub by_category: Vec<CountBytes>,
    pub by_source: Vec<CountBytes>,
    pub images_with_exif_date: i64,
    pub ocr_available: bool,
    pub last_run: Option<serde_json::Value>,
}

fn grouped(conn: &Connection, column: &str, filter: &str) -> AppResult<Vec<CountBytes>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT COALESCE({column}, '–'), COUNT(*), COALESCE(SUM(size_bytes), 0) FROM files
         WHERE is_duplicate = 0 AND classified_at IS NOT NULL AND {filter}
         GROUP BY 1 ORDER BY 3 DESC"
    ))?;
    let rows = stmt.query_map([], |r| Ok(CountBytes { key: r.get(0)?, files: r.get(1)?, bytes: r.get(2)? }))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn summary(conn: &Connection) -> AppResult<ClassifySummary> {
    let (unique, classified, exif): (i64, i64, i64) = conn.query_row(
        "SELECT COUNT(*), COALESCE(SUM(classified_at IS NOT NULL), 0),
                COALESCE(SUM(media_type = 'IMAGE' AND exif_date IS NOT NULL), 0)
         FROM files WHERE is_duplicate = 0",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    Ok(ClassifySummary {
        unique_files: unique,
        classified,
        pending: unique - classified,
        by_media: grouped(conn, "media_type", "1 = 1")?,
        by_orientation: grouped(conn, "orientation", "media_type = 'IMAGE'")?,
        by_category: grouped(conn, "doc_category", "media_type = 'DOCUMENT'")?,
        by_source: grouped(conn, "classify_source", "media_type = 'DOCUMENT'")?,
        images_with_exif_date: exif,
        ocr_available: crate::classify::ocr::available(),
        last_run: settings::get(conn, KEY_LAST_RUN)?.and_then(|s| serde_json::from_str(&s).ok()),
    })
}

// ---------------------------------------------------------------------------
// Blueprint preview
// ---------------------------------------------------------------------------

pub(crate) const FACT_COLUMNS: &str = "f.id, f.root_id, f.path, f.filename, f.extension, f.size_bytes, f.modified_at, f.media_type, \
     f.orientation, f.exif_date, f.doc_date, f.doc_category, f.detected_sender, f.suggested_name";

pub(crate) fn facts_from_row(r: &Row<'_>, names: &HashMap<i64, String>) -> rusqlite::Result<(i64, String, i64, FileFacts)> {
    let root_id: i64 = r.get(1)?;
    let ext: Option<String> = r.get(4)?;
    let media: Option<String> = r.get(7)?;
    let orientation: Option<String> = r.get(8)?;
    Ok((
        r.get(0)?,
        r.get(2)?,
        r.get(5)?,
        FileFacts {
            filename: r.get(3)?,
            media_type: Some(media.map(|m| MediaType::parse(&m)).unwrap_or_else(|| crate::classify::media::media_type_for(ext.as_deref()))),
            extension: ext,
            orientation: orientation.as_deref().and_then(|o| match o {
                "PORTRAIT" => Some(Orientation::Portrait),
                "LANDSCAPE" => Some(Orientation::Landscape),
                "SQUARE" => Some(Orientation::Square),
                _ => None,
            }),
            exif_date: r.get(9)?,
            doc_date: r.get(10)?,
            modified_at: r.get(6)?,
            doc_category: r.get(11)?,
            sender: r.get(12)?,
            suggested_name: r.get(13)?,
            source_label: names.get(&root_id).cloned().unwrap_or_default(),
        },
    ))
}

pub(crate) fn root_names(conn: &Connection) -> AppResult<HashMap<i64, String>> {
    Ok(roots::list_roots(conn)?.into_iter().map(|r| (r.id, r.display_name)).collect())
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderPreview {
    /// First two levels of the target folder, e.g. `01_Bilder\Hochformat`.
    pub folder: String,
    pub files: i64,
    pub bytes: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SampleTarget {
    pub file_id: i64,
    pub source_path: String,
    pub target_path: String,
    pub rule_id: Option<String>,
    pub renamed: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BlueprintPreview {
    pub folders: Vec<FolderPreview>,
    /// Up to 4 example files per rule (and the fallback).
    pub samples: Vec<SampleTarget>,
    pub total_files: i64,
    pub total_bytes: i64,
    pub unclassified: i64,
}

/// Routes every unique file through `bp` (not saved yet) and aggregates the
/// result. Pure computation on the index, nothing on disk.
pub fn preview(conn: &Connection, bp: &Blueprint, categories: &[CategoryRule]) -> AppResult<BlueprintPreview> {
    blueprint::validate(bp).map_err(AppError::Validation)?;
    let names = root_names(conn)?;
    let mut stmt = conn.prepare(&format!(
        "SELECT {FACT_COLUMNS}, f.classified_at IS NULL FROM files f WHERE f.is_duplicate = 0 ORDER BY f.modified_at DESC"
    ))?;
    let mut rows = stmt.query([])?;
    let mut folders: BTreeMap<String, (i64, i64)> = BTreeMap::new();
    let mut samples: Vec<SampleTarget> = Vec::new();
    let mut per_rule: HashMap<Option<String>, usize> = HashMap::new();
    let (mut total, mut bytes, mut unclassified) = (0i64, 0i64, 0i64);
    while let Some(r) = rows.next()? {
        let (id, path, size, facts) = facts_from_row(r, &names)?;
        if r.get::<_, bool>(14)? {
            unclassified += 1;
        }
        let t = blueprint::target_for(bp, categories, &facts);
        let mut parts = t.relative_path.split('\\').collect::<Vec<_>>();
        parts.pop(); // file name
        let key = parts.iter().take(2).copied().collect::<Vec<_>>().join("\\");
        let e = folders.entry(key).or_default();
        e.0 += 1;
        e.1 += size;
        total += 1;
        bytes += size;
        let n = per_rule.entry(t.rule_id.clone()).or_default();
        if *n < 4 {
            *n += 1;
            samples.push(SampleTarget { file_id: id, source_path: path, target_path: t.relative_path, rule_id: t.rule_id, renamed: t.renamed });
        }
    }
    let mut folders: Vec<FolderPreview> =
        folders.into_iter().map(|(folder, (files, bytes))| FolderPreview { folder, files, bytes }).collect();
    folders.sort_by_key(|f| std::cmp::Reverse(f.bytes));
    Ok(BlueprintPreview { folders, samples, total_files: total, total_bytes: bytes, unclassified })
}

/// Renders a rename template for one example file (live preview in the
/// editor). Returns the source path and the resulting file name.
pub fn render_example(conn: &Connection, template: &str, file_id: Option<i64>, categories: &[CategoryRule]) -> AppResult<(String, String)> {
    let names = root_names(conn)?;
    let sql = match file_id {
        Some(_) => format!("SELECT {FACT_COLUMNS} FROM files f WHERE f.id = ?1"),
        None => format!(
            "SELECT {FACT_COLUMNS} FROM files f WHERE ?1 IS NULL AND f.is_duplicate = 0 AND f.media_type = 'IMAGE'
             ORDER BY f.exif_date IS NULL, f.modified_at DESC LIMIT 1"
        ),
    };
    let found = conn.query_row(&sql, [file_id], |r| facts_from_row(r, &names));
    let (_, path, _, facts) = match found {
        Ok(v) => v,
        Err(rusqlite::Error::QueryReturnedNoRows) => (
            0,
            "D:\\BackUp1\\Fotos\\IMG_4411.JPG".to_string(),
            0,
            FileFacts {
                filename: "IMG_4411.JPG".into(),
                extension: Some("JPG".into()),
                media_type: Some(MediaType::Image),
                orientation: Some(Orientation::Landscape),
                exif_date: Some("2019-07-14 09:05:03".into()),
                source_label: "BackUp1".into(),
                ..Default::default()
            },
        ),
        Err(e) => return Err(e.into()),
    };
    // Same rules as the real plan: extension appended, name sanitised.
    let probe = Blueprint {
        rules: vec![blueprint::RouteRule {
            id: "probe".into(),
            label: "Vorschau".into(),
            enabled: true,
            media_types: vec![],
            extensions: vec![],
            doc_categories: vec![],
            folder: "_".into(),
            rename: template.to_string(),
        }],
        fallback_folder: "_".into(),
    };
    let target = blueprint::target_for(&probe, categories, &facts);
    let name = target.relative_path.rsplit('\\').next().unwrap_or_default().to_string();
    Ok((path, name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Database;

    fn setup(c: &mut Connection) -> AppResult<i64> {
        let root = roots::add_source(c, "D:\\BackUp1", None)?.id;
        c.execute("INSERT INTO directories (root_id, path, name) VALUES (?1, 'D:\\BackUp1', 'BackUp1')", [root])?;
        let dir = c.last_insert_rowid();
        for (path, name, ext, size) in [
            ("D:\\BackUp1\\a.jpg", "a.jpg", "jpg", 100),
            ("D:\\BackUp1\\r.pdf", "r.pdf", "pdf", 50),
            ("D:\\BackUp1\\x.bin", "x.bin", "bin", 10),
        ] {
            c.execute(
                "INSERT INTO files (root_id, dir_id, path, filename, extension, size_bytes, modified_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 1600000000)",
                params![root, dir, path, name, ext, size],
            )?;
        }
        Ok(root)
    }

    #[test]
    fn results_summary_preview() {
        let db = Database::open_in_memory().unwrap();
        db.with_conn(|c| {
            setup(c)?;
            let work = pending(c)?;
            assert_eq!(work.len(), 3);
            let id = |n: &str| work.iter().find(|w| w.filename == n).unwrap().id;
            store_results(
                c,
                &[
                    ClassifyResult {
                        id: id("a.jpg"),
                        media_type: Some(MediaType::Image),
                        orientation: Some(Orientation::Portrait),
                        exif_date: Some("2018-05-01 10:00:00".into()),
                        source: "EXIF",
                        ..Default::default()
                    },
                    ClassifyResult {
                        id: id("r.pdf"),
                        media_type: Some(MediaType::Document),
                        doc_category: Some("RECHNUNG".into()),
                        doc_date: Some("2021-04-08".into()),
                        source: "RULES",
                        ..Default::default()
                    },
                ],
            )?;
            assert_eq!(pending(c)?.len(), 1);
            let s = summary(c)?;
            assert_eq!((s.unique_files, s.classified, s.pending, s.images_with_exif_date), (3, 2, 1, 1));
            assert_eq!(s.by_category[0].key, "RECHNUNG");

            let cats = get_settings(c)?.categories;
            let p = preview(c, &Blueprint::default(), &cats)?;
            assert_eq!((p.total_files, p.unclassified), (3, 1));
            let folders: Vec<&str> = p.folders.iter().map(|f| f.folder.as_str()).collect();
            assert!(folders.contains(&"01_Bilder\\Hochformat"));
            assert!(folders.contains(&"02_Dokumente\\Rechnungen"));
            assert!(folders.contains(&"99_Unsortiert"));
            assert!(p.samples.iter().any(|s| s.target_path == "02_Dokumente\\Rechnungen\\2021\\r.pdf"));

            let (_, rendered) = render_example(c, "{year}_{orig_name}", None, &cats)?;
            assert_eq!(rendered, "2018_a.jpg");

            assert_eq!(reset(c, "DOCUMENTS")?, 1);
            assert_eq!(pending(c)?.len(), 2);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn settings_roundtrip_and_validation() {
        let db = Database::open_in_memory().unwrap();
        db.with_conn(|c| {
            let mut s = get_settings(c)?;
            assert_eq!(s.categories.len(), 5);
            s.ollama.enabled = true;
            s.ollama.model = String::new();
            assert!(set_settings(c, s.clone()).is_err());
            s.ollama.model = "qwen2.5".into();
            s.ollama.url = "http://localhost:11434/".into();
            let saved = set_settings(c, s)?;
            assert_eq!(saved.ollama.url, "http://localhost:11434");
            assert_eq!(get_settings(c)?.ollama.model, "qwen2.5");

            let mut bp = get_blueprint(c)?;
            bp.rules[0].folder = "{nope}".into();
            assert!(set_blueprint(c, &bp).is_err());
            bp.rules[0].folder = "Fotos/{year}".into();
            set_blueprint(c, &bp)?;
            assert_eq!(get_blueprint(c)?.rules[0].folder, "Fotos/{year}");
            Ok(())
        })
        .unwrap();
    }
}
