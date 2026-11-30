//! Built-in, zero-setup document classifier: German and English keywords per
//! category, plus heuristics for sender and document date. The category
//! list and keywords are user-editable (View 4) and stored as JSON in the
//! `settings` table.

use std::sync::OnceLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

/// Category id used for spreadsheets (assigned by extension).
pub const TABLE_ID: &str = "TABELLE";
/// Fallback when nothing matches.
pub const OTHER_ID: &str = "SONSTIGES";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoryRule {
    /// Stored in `files.doc_category`, e.g. `RECHNUNG`.
    pub id: String,
    /// Folder name used by `{doc_category}` in the blueprint.
    pub folder: String,
    /// Case-insensitive words or phrases; `/regex/` for a regular expression.
    pub keywords: Vec<String>,
}

pub fn default_rules() -> Vec<CategoryRule> {
    let rule = |id: &str, folder: &str, kw: &[&str]| CategoryRule {
        id: id.into(),
        folder: folder.into(),
        keywords: kw.iter().map(|s| s.to_string()).collect(),
    };
    vec![
        rule(
            "RECHNUNG",
            "Rechnungen",
            &[
                "Rechnung", "Rechnungsnummer", "Rechnungsdatum", "Invoice", "Invoice number", "MwSt", "USt-IdNr", "Umsatzsteuer",
                "Zahlungsziel", "Betrag", "Gesamtbetrag", "zu zahlen", "Amount due", "VAT", "Quittung", "Receipt",
            ],
        ),
        rule(
            "VERTRAG",
            "Vertraege",
            &[
                "Vertrag", "Vereinbarung", "Kündigung", "Laufzeit", "AGB", "Police", "Versicherungsschein", "Vertragsnummer",
                "Mietvertrag", "Arbeitsvertrag", "Contract", "Agreement", "Terms and Conditions", "Unterschrift",
            ],
        ),
        rule(
            "FINANZEN",
            "Finanzen_Steuern",
            &[
                "Kontoauszug", "Finanzamt", "Steuerbescheid", "Steuererklärung", "Gehaltsabrechnung", "Lohnsteuer", "Lohnsteuerbescheinigung",
                "Steuer-ID", "Steuernummer", "IBAN", "Depot", "Bank statement", "Payslip", "Tax",
            ],
        ),
        rule(TABLE_ID, "Tabellen", &[]),
        rule(OTHER_ID, "Sonstige_Dokumente", &[]),
    ]
}

/// Ensures the two fixed categories exist and ids are clean upper-case slugs.
pub fn normalize_rules(mut rules: Vec<CategoryRule>) -> Vec<CategoryRule> {
    for r in &mut rules {
        r.id = r
            .id
            .trim()
            .to_uppercase()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        r.folder = crate::classify::blueprint::sanitize_segment(&r.folder);
        r.keywords = r.keywords.iter().map(|k| k.trim().to_string()).filter(|k| !k.is_empty()).collect();
    }
    rules.retain(|r| !r.id.is_empty());
    let mut seen = std::collections::HashSet::new();
    rules.retain(|r| seen.insert(r.id.clone()));
    for fixed in default_rules().into_iter().filter(|r| r.id == TABLE_ID || r.id == OTHER_ID) {
        if !rules.iter().any(|r| r.id == fixed.id) {
            rules.push(fixed);
        }
    }
    rules
}

/// Compiled form of the rules, built once per classification run.
pub struct Matcher {
    categories: Vec<(String, Vec<Regex>)>,
}

impl Matcher {
    pub fn new(rules: &[CategoryRule]) -> Self {
        let categories = rules
            .iter()
            .filter(|r| r.id != TABLE_ID && r.id != OTHER_ID)
            .map(|r| (r.id.clone(), r.keywords.iter().filter_map(|k| compile_keyword(k)).collect()))
            .collect();
        Self { categories }
    }

    /// Best category for a text (and the file name, which counts double).
    /// Returns `None` when no keyword matches.
    pub fn classify(&self, text: &str, filename: &str) -> Option<String> {
        let mut best: Option<(&str, usize)> = None;
        for (id, patterns) in &self.categories {
            let score: usize = patterns
                .iter()
                .map(|re| re.find_iter(text).take(5).count() + 2 * usize::from(re.is_match(filename)))
                .sum();
            if score > 0 && best.map_or(true, |(_, s)| score > s) {
                best = Some((id, score));
            }
        }
        best.map(|(id, _)| id.to_string())
    }
}

fn compile_keyword(k: &str) -> Option<Regex> {
    if k.len() > 2 && k.starts_with('/') && k.ends_with('/') {
        return Regex::new(&format!("(?i){}", &k[1..k.len() - 1])).ok();
    }
    // Whole words, so "Tax" does not match "Taxi"; umlauts count as letters.
    Regex::new(&format!(r"(?i)(?:^|[^\p{{L}}\p{{N}}]){}(?:$|[^\p{{L}}\p{{N}}])", regex::escape(k))).ok()
}

fn sender_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"((?:[A-ZÄÖÜ0-9][\p{L}0-9&.\-]*\s+){0,3}[A-ZÄÖÜ0-9][\p{L}0-9&.\-]*)\s+(GmbH\s*&\s*Co\.\s*KG|GmbH|AG|KGaA|KG|SE|e\.\s?V\.|GbR|UG(?:\s*\(haftungsbeschränkt\))?|OHG|Ltd\.?|Inc\.?|LLC|S\.A\.|B\.V\.)(?:[^\p{L}]|$)",
        )
        .unwrap()
    })
}

/// First company-like name ("Telekom Deutschland GmbH") in the text.
pub fn detect_sender(text: &str) -> Option<String> {
    let head: String = text.chars().take(800).collect();
    let caps = sender_regex().captures(&head)?;
    let name = caps.get(1)?.as_str().trim();
    // Drop leading generic words that often precede the company name.
    let name = name
        .split_whitespace()
        .skip_while(|w| ["Ihre", "Ihr", "Von", "From", "Die", "Der", "Das", "Rechnung", "Invoice"].contains(w))
        .collect::<Vec<_>>()
        .join(" ");
    if name.is_empty() {
        return None;
    }
    Some(format!("{} {}", name, caps.get(2)?.as_str().split_whitespace().collect::<Vec<_>>().join(" ")))
}

fn date_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?i)\b(?:(\d{1,2})\.\s?(\d{1,2})\.\s?(\d{4})|(\d{4})-(\d{2})-(\d{2})|(\d{1,2})\.?\s+(januar|jänner|februar|märz|maerz|april|mai|juni|juli|august|september|oktober|november|dezember|january|february|march|may|june|july|october|december)\s+(\d{4}))\b",
        )
        .unwrap()
    })
}

fn month_number(name: &str) -> Option<u32> {
    let n = name.to_lowercase();
    let months = [
        ("jan", 1), ("jän", 1), ("feb", 2), ("mär", 3), ("mae", 3), ("mar", 3), ("apr", 4), ("mai", 5), ("may", 5), ("jun", 6),
        ("jul", 7), ("aug", 8), ("sep", 9), ("okt", 10), ("oct", 10), ("nov", 11), ("dez", 12), ("dec", 12),
    ];
    months.iter().find(|(p, _)| n.starts_with(p)).map(|(_, m)| *m)
}

/// First plausible date in the text as `YYYY-MM-DD`.
pub fn detect_date(text: &str, max_year: i32) -> Option<String> {
    for c in date_regex().captures_iter(text).take(20) {
        let num = |i: usize| c.get(i).and_then(|m| m.as_str().parse::<u32>().ok());
        let (y, m, d) = if let (Some(d), Some(m), Some(y)) = (num(1), num(2), num(3)) {
            (y, m, d)
        } else if let (Some(y), Some(m), Some(d)) = (num(4), num(5), num(6)) {
            (y, m, d)
        } else if let (Some(d), Some(m), Some(y)) = (num(7), c.get(8).and_then(|m| month_number(m.as_str())), num(9)) {
            (y, m, d)
        } else {
            continue;
        };
        if (1950..=max_year as u32).contains(&y) && (1..=12).contains(&m) && (1..=31).contains(&d) {
            return Some(format!("{y:04}-{m:02}-{d:02}"));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyword_classification() {
        let m = Matcher::new(&default_rules());
        assert_eq!(m.classify("Rechnung Nr. 4711, MwSt 19 %, Zahlungsziel 14 Tage", "scan.pdf").as_deref(), Some("RECHNUNG"));
        assert_eq!(m.classify("Ihr Mietvertrag: Laufzeit und Kündigung", "x.pdf").as_deref(), Some("VERTRAG"));
        assert_eq!(m.classify("Kontoauszug 03/2024 IBAN DE12…", "a.pdf").as_deref(), Some("FINANZEN"));
        assert_eq!(m.classify("Einladung zum Grillfest", "grill.pdf"), None);
        // Whole words only: "Taxi" is not "Tax".
        assert_eq!(m.classify("Taxifahrt", "x.pdf"), None);
        // File name counts double.
        assert_eq!(m.classify("Betrag", "Mietvertrag_2020.pdf").as_deref(), Some("VERTRAG"));
    }

    #[test]
    fn custom_rules_and_regex() {
        let mut rules = default_rules();
        rules.insert(0, CategoryRule { id: "arzt brief".into(), folder: "Ärzt:e".into(), keywords: vec!["/befund\\w*/".into()] });
        let rules = normalize_rules(rules);
        assert_eq!(rules[0].id, "ARZT_BRIEF");
        assert_eq!(rules[0].folder, "Ärzt_e");
        let m = Matcher::new(&rules);
        assert_eq!(m.classify("Befundbericht vom 3.4.", "x").as_deref(), Some("ARZT_BRIEF"));
        // Fixed categories cannot be removed.
        let only = normalize_rules(vec![]);
        assert!(only.iter().any(|r| r.id == TABLE_ID) && only.iter().any(|r| r.id == OTHER_ID));
    }

    #[test]
    fn sender_and_date() {
        assert_eq!(
            detect_sender("Rechnung Telekom Deutschland GmbH Landgrabenweg 151").as_deref(),
            Some("Telekom Deutschland GmbH")
        );
        assert_eq!(detect_sender("Stadtwerke Köthen GmbH & Co. KG, Abrechnung").as_deref(), Some("Stadtwerke Köthen GmbH & Co. KG"));
        assert_eq!(detect_sender("hallo welt"), None);
        assert_eq!(detect_date("Datum: 08.04.2021 Betrag", 2030).as_deref(), Some("2021-04-08"));
        assert_eq!(detect_date("am 8. April 2021", 2030).as_deref(), Some("2021-04-08"));
        assert_eq!(detect_date("2019-12-31", 2030).as_deref(), Some("2019-12-31"));
        assert_eq!(detect_date("Tel. 12.34.5678", 2030), None);
    }
}
