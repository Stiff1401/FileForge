//! Target-folder blueprint (Module E, editor in View 4): an ordered list of
//! routing rules. The first rule whose conditions match a file decides its
//! folder and, optionally, its new file name. Phase 5 uses [`target_for`]
//! to build the migration plan.

use chrono::{Datelike, Local, NaiveDateTime, TimeZone, Timelike};
use serde::{Deserialize, Serialize};

use super::media::{MediaType, Orientation};
use super::rules::CategoryRule;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RouteRule {
    pub id: String,
    pub label: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Matches when the file has one of these media types (empty = any).
    #[serde(default)]
    pub media_types: Vec<MediaType>,
    /// Lower-case extensions without dot (empty = any).
    #[serde(default)]
    pub extensions: Vec<String>,
    /// Document category ids (empty = any).
    #[serde(default)]
    pub doc_categories: Vec<String>,
    /// Relative folder with placeholders, `/`-separated.
    pub folder: String,
    /// New file name with placeholders; empty keeps the original name.
    #[serde(default)]
    pub rename: String,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Blueprint {
    pub rules: Vec<RouteRule>,
    /// Folder for files no rule matches.
    pub fallback_folder: String,
}

impl Default for Blueprint {
    fn default() -> Self {
        let rule = |id: &str, label: &str, media: &[MediaType], folder: &str| RouteRule {
            id: id.into(),
            label: label.into(),
            enabled: true,
            media_types: media.to_vec(),
            extensions: vec![],
            doc_categories: vec![],
            folder: folder.into(),
            rename: String::new(),
        };
        Blueprint {
            rules: vec![
                rule("bilder", "Bilder", &[MediaType::Image], "01_Bilder/{orientation}/{year}"),
                rule("dokumente", "Dokumente", &[MediaType::Document], "02_Dokumente/{doc_category}/{year}"),
                rule("apps", "Programme & Images", &[MediaType::App], "03_Apps"),
                rule("musik", "Musik", &[MediaType::Audio], "04_Musik"),
                rule("videos", "Videos", &[MediaType::Video], "05_Videos"),
            ],
            fallback_folder: "99_Unsortiert".into(),
        }
    }
}

/// Everything the templates can refer to.
#[derive(Debug, Clone, Default)]
pub struct FileFacts {
    pub filename: String,
    pub extension: Option<String>,
    pub media_type: Option<MediaType>,
    pub orientation: Option<Orientation>,
    /// `YYYY-MM-DD HH:MM:SS`
    pub exif_date: Option<String>,
    /// `YYYY-MM-DD`
    pub doc_date: Option<String>,
    pub modified_at: Option<i64>,
    pub doc_category: Option<String>,
    pub sender: Option<String>,
    pub suggested_name: Option<String>,
    pub source_label: String,
}

pub const PLACEHOLDERS: &[(&str, &str)] = &[
    ("{year}", "Jahr (Aufnahme-, Dokument- oder Änderungsdatum)"),
    ("{month}", "Monat, zweistellig"),
    ("{day}", "Tag, zweistellig"),
    ("{hour}", "Stunde"),
    ("{min}", "Minute"),
    ("{sec}", "Sekunde"),
    ("{orig_name}", "Ursprünglicher Dateiname ohne Endung"),
    ("{ext}", "Dateiendung, klein"),
    ("{orientation}", "Hochformat / Querformat / Quadratisch"),
    ("{doc_category}", "Dokument-Kategorie (Ordnername)"),
    ("{sender}", "Erkannter Absender"),
    ("{suggested_name}", "Dateiname-Vorschlag von Ollama"),
    ("{media}", "Bilder / Dokumente / Videos / …"),
    ("{source}", "Name der Quelle"),
];

const RESERVED: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9", "LPT1", "LPT2", "LPT3",
    "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];
const MAX_SEGMENT: usize = 120;

/// Makes one path segment valid on Windows: no `<>:"/\|?*` or control
/// characters, no trailing dots/spaces, no reserved device names.
pub fn sanitize_segment(s: &str) -> String {
    let mut out: String = s
        .chars()
        .map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '_' } else { c })
        .collect();
    out = out.trim().trim_end_matches(['.', ' ']).to_string();
    if out.chars().count() > MAX_SEGMENT {
        out = out.chars().take(MAX_SEGMENT).collect::<String>().trim_end_matches(['.', ' ']).to_string();
    }
    let stem = out.split('.').next().unwrap_or("").to_ascii_uppercase();
    if RESERVED.contains(&stem.as_str()) {
        out.insert(0, '_');
    }
    out
}

struct When {
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    min: u32,
    sec: u32,
}

fn when(f: &FileFacts) -> Option<When> {
    if let Some(dt) = f.exif_date.as_deref().and_then(|d| NaiveDateTime::parse_from_str(d, "%Y-%m-%d %H:%M:%S").ok()) {
        return Some(When { year: dt.year(), month: dt.month(), day: dt.day(), hour: dt.hour(), min: dt.minute(), sec: dt.second() });
    }
    if let Some(d) = f.doc_date.as_deref().and_then(|d| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").ok()) {
        return Some(When { year: d.year(), month: d.month(), day: d.day(), hour: 0, min: 0, sec: 0 });
    }
    let dt = Local.timestamp_opt(f.modified_at?, 0).single()?;
    Some(When { year: dt.year(), month: dt.month(), day: dt.day(), hour: dt.hour(), min: dt.minute(), sec: dt.second() })
}

fn media_label(m: Option<MediaType>) -> &'static str {
    match m {
        Some(MediaType::Image) => "Bilder",
        Some(MediaType::Document) => "Dokumente",
        Some(MediaType::Video) => "Videos",
        Some(MediaType::Audio) => "Musik",
        Some(MediaType::App) => "Apps",
        Some(MediaType::Archive) => "Archive",
        _ => "Sonstiges",
    }
}

fn stem(filename: &str) -> &str {
    match filename.rfind('.') {
        Some(i) if i > 0 => &filename[..i],
        _ => filename,
    }
}

/// Replaces placeholders. Values are sanitized; `/` in the template keeps
/// separating folders.
pub fn render(template: &str, f: &FileFacts, categories: &[CategoryRule]) -> String {
    let w = when(f);
    let two = |v: Option<u32>| v.map(|v| format!("{v:02}")).unwrap_or_else(|| "00".into());
    let category_folder = f
        .doc_category
        .as_deref()
        .map(|id| categories.iter().find(|c| c.id == id).map(|c| c.folder.clone()).unwrap_or_else(|| id.to_string()))
        .unwrap_or_else(|| "Sonstige_Dokumente".into());
    let values: [(&str, String); 14] = [
        ("{year}", w.as_ref().map(|w| w.year.to_string()).unwrap_or_else(|| "Ohne_Datum".into())),
        ("{month}", two(w.as_ref().map(|w| w.month))),
        ("{day}", two(w.as_ref().map(|w| w.day))),
        ("{hour}", two(w.as_ref().map(|w| w.hour))),
        ("{min}", two(w.as_ref().map(|w| w.min))),
        ("{sec}", two(w.as_ref().map(|w| w.sec))),
        ("{orig_name}", stem(&f.filename).to_string()),
        ("{ext}", f.extension.clone().unwrap_or_default().to_lowercase()),
        ("{orientation}", f.orientation.map(|o| o.german().to_string()).unwrap_or_else(|| "Unbekannt".into())),
        ("{doc_category}", category_folder),
        ("{sender}", f.sender.clone().filter(|s| !s.is_empty()).unwrap_or_else(|| "Unbekannt".into())),
        ("{suggested_name}", f.suggested_name.clone().filter(|s| !s.is_empty()).unwrap_or_else(|| stem(&f.filename).to_string())),
        ("{media}", media_label(f.media_type).to_string()),
        ("{source}", f.source_label.clone()),
    ];
    let mut out = template.to_string();
    for (key, value) in &values {
        if out.contains(key) {
            out = out.replace(key, &value.replace(['/', '\\'], "_"));
        }
    }
    out
}

fn matches(rule: &RouteRule, f: &FileFacts) -> bool {
    if !rule.enabled {
        return false;
    }
    if !rule.media_types.is_empty() && !f.media_type.is_some_and(|m| rule.media_types.contains(&m)) {
        return false;
    }
    if !rule.extensions.is_empty() {
        let ext = f.extension.as_deref().unwrap_or("").to_lowercase();
        if !rule.extensions.iter().any(|e| e.trim_start_matches('.').eq_ignore_ascii_case(&ext)) {
            return false;
        }
    }
    if !rule.doc_categories.is_empty() && !f.doc_category.as_ref().is_some_and(|c| rule.doc_categories.contains(c)) {
        return false;
    }
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Target {
    /// Id of the matching rule; `None` = fallback folder.
    pub rule_id: Option<String>,
    /// Relative to the target vault, `\`-separated.
    pub relative_path: String,
    pub renamed: bool,
}

/// Relative target path (folder + file name) for one file.
pub fn target_for(bp: &Blueprint, categories: &[CategoryRule], f: &FileFacts) -> Target {
    let rule = bp.rules.iter().find(|r| matches(r, f));
    let folder_tpl = rule.map(|r| r.folder.as_str()).unwrap_or(bp.fallback_folder.as_str());
    let folder: Vec<String> = render(folder_tpl, f, categories)
        .split(['/', '\\'])
        .map(sanitize_segment)
        .filter(|s| !s.is_empty())
        .collect();

    let rename_tpl = rule.map(|r| r.rename.trim()).unwrap_or("");
    let (name, renamed) = if rename_tpl.is_empty() {
        (sanitize_segment(&f.filename), false)
    } else {
        let mut n = render(rename_tpl, f, categories);
        let ext = f.extension.clone().unwrap_or_default().to_lowercase();
        if !ext.is_empty() && !n.to_lowercase().ends_with(&format!(".{ext}")) {
            n = format!("{n}.{ext}");
        }
        let n = sanitize_segment(&n);
        let renamed = n != f.filename;
        (n, renamed)
    };
    let mut parts = folder;
    parts.push(if name.is_empty() { "_".into() } else { name });
    Target { rule_id: rule.map(|r| r.id.clone()), relative_path: parts.join("\\"), renamed }
}

/// Checks a blueprint before saving; returns German messages.
pub fn validate(bp: &Blueprint) -> Result<(), String> {
    if bp.fallback_folder.trim().is_empty() {
        return Err("Der Ordner für nicht zugeordnete Dateien darf nicht leer sein.".into());
    }
    let mut ids = std::collections::HashSet::new();
    for r in &bp.rules {
        if r.folder.trim().is_empty() {
            return Err(format!("Regel „{}“: Zielordner fehlt.", r.label));
        }
        if !ids.insert(&r.id) {
            return Err(format!("Regel-ID „{}“ ist doppelt.", r.id));
        }
        for tpl in [&r.folder, &r.rename] {
            let mut rest = tpl.as_str();
            while let Some(open) = rest.find('{') {
                let Some(close) = rest[open..].find('}') else {
                    return Err(format!("Regel „{}“: „{{“ ohne schließende Klammer.", r.label));
                };
                let ph = &rest[open..open + close + 1];
                if !PLACEHOLDERS.iter().any(|(p, _)| *p == ph) {
                    return Err(format!("Regel „{}“: unbekannter Platzhalter {ph}.", r.label));
                }
                rest = &rest[open + close + 1..];
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::classify::rules::default_rules;

    fn photo() -> FileFacts {
        FileFacts {
            filename: "IMG_4411.JPG".into(),
            extension: Some("JPG".into()),
            media_type: Some(MediaType::Image),
            orientation: Some(Orientation::Portrait),
            exif_date: Some("2019-07-14 09:05:03".into()),
            source_label: "BackUp1".into(),
            ..Default::default()
        }
    }

    #[test]
    fn default_routes() {
        let bp = Blueprint::default();
        let cats = default_rules();
        assert_eq!(target_for(&bp, &cats, &photo()).relative_path, "01_Bilder\\Hochformat\\2019\\IMG_4411.JPG");

        let invoice = FileFacts {
            filename: "scan.pdf".into(),
            extension: Some("pdf".into()),
            media_type: Some(MediaType::Document),
            doc_category: Some("RECHNUNG".into()),
            doc_date: Some("2021-04-08".into()),
            ..Default::default()
        };
        assert_eq!(target_for(&bp, &cats, &invoice).relative_path, "02_Dokumente\\Rechnungen\\2021\\scan.pdf");

        let unknown = FileFacts { filename: "a.xyz".into(), extension: Some("xyz".into()), media_type: Some(MediaType::Other), ..Default::default() };
        let t = target_for(&bp, &cats, &unknown);
        assert_eq!((t.rule_id, t.relative_path.as_str()), (None, "99_Unsortiert\\a.xyz"));
    }

    #[test]
    fn rename_template() {
        let mut bp = Blueprint::default();
        bp.rules[0].rename = "{year}-{month}-{day}_{hour}-{min}-{sec}_{orig_name}.{ext}".into();
        let t = target_for(&bp, &default_rules(), &photo());
        assert_eq!(t.relative_path, "01_Bilder\\Hochformat\\2019\\2019-07-14_09-05-03_IMG_4411.jpg");
        assert!(t.renamed);
        // Extension is appended when the template leaves it out.
        bp.rules[0].rename = "{source}_{orig_name}".into();
        assert!(target_for(&bp, &default_rules(), &photo()).relative_path.ends_with("BackUp1_IMG_4411.jpg"));
    }

    #[test]
    fn sanitizing() {
        assert_eq!(sanitize_segment("Rechnung: 04/2021?"), "Rechnung_ 04_2021_");
        assert_eq!(sanitize_segment("con.txt"), "_con.txt");
        assert_eq!(sanitize_segment("ende. . "), "ende");
        let f = FileFacts { sender: Some("A/B GmbH".into()), filename: "x.pdf".into(), extension: Some("pdf".into()), ..Default::default() };
        assert_eq!(render("{sender}", &f, &[]), "A_B GmbH");
        assert_eq!(render("{year}", &f, &[]), "Ohne_Datum");
    }

    #[test]
    fn validation() {
        let mut bp = Blueprint::default();
        assert!(validate(&bp).is_ok());
        bp.rules[0].folder = "01_Bilder/{jahr}".into();
        assert!(validate(&bp).unwrap_err().contains("{jahr}"));
        bp.rules[0].folder = "01_Bilder/{year".into();
        assert!(validate(&bp).is_err());
    }
}
