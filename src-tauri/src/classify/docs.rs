//! Text extraction for the document classifier. Only the beginning of a
//! document is needed (first ~2,000 characters), so PDFs are read page by
//! page and stop early, Word files only parse `word/document.xml`, and plain
//! text reads a small prefix. Files are opened read-only.

use std::io::Read;
use std::path::Path;

/// Characters of text handed to the classifier.
pub const MAX_CHARS: usize = 2_000;
/// PDFs larger than this are classified by file name only (parsing a 500 MB
/// scan just to find no text layer is not worth it).
const MAX_PDF_BYTES: u64 = 32 * 1024 * 1024;
const MAX_PDF_PAGES: u32 = 3;
const MAX_DOCX_XML_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Extracted {
    Text(String),
    /// Readable, but no text (scanned PDF without text layer, empty file).
    NoText,
    /// Format without a text extractor (e.g. legacy `.doc`) or too large.
    Unsupported,
}

fn clip(mut s: String) -> String {
    // Collapse whitespace so 2,000 characters carry as much text as possible.
    let mut out = String::with_capacity(s.len().min(MAX_CHARS * 4));
    let mut last_space = true;
    for ch in s.drain(..) {
        if ch.is_whitespace() {
            if !last_space {
                out.push(' ');
                last_space = true;
            }
        } else if !ch.is_control() {
            out.push(ch);
            last_space = false;
        }
        if out.chars().count() >= MAX_CHARS {
            break;
        }
    }
    out.trim().to_string()
}

fn finish(text: String) -> Extracted {
    let t = clip(text);
    if t.chars().filter(|c| c.is_alphanumeric()).count() < 8 {
        Extracted::NoText
    } else {
        Extracted::Text(t)
    }
}

pub fn extract(path: &Path, extension: &str, size: u64) -> std::io::Result<Extracted> {
    match extension.to_ascii_lowercase().as_str() {
        "pdf" => {
            if size > MAX_PDF_BYTES {
                return Ok(Extracted::Unsupported);
            }
            pdf_text(path)
        }
        "docx" => docx_text(path),
        "txt" | "md" | "csv" | "rtf" => plain_text(path),
        _ => Ok(Extracted::Unsupported),
    }
}

fn plain_text(path: &Path) -> std::io::Result<Extracted> {
    let mut buf = Vec::with_capacity(MAX_CHARS * 4);
    std::fs::File::open(path)?.take((MAX_CHARS * 4) as u64).read_to_end(&mut buf)?;
    // UTF-8 first, Windows-1252/Latin-1 as fallback (old German text files).
    let text = match String::from_utf8(buf) {
        Ok(s) => s,
        Err(e) => e.into_bytes().iter().map(|&b| b as char).collect(),
    };
    Ok(finish(text.trim_start_matches('\u{feff}').to_string()))
}

fn pdf_text(path: &Path) -> std::io::Result<Extracted> {
    let bytes = std::fs::read(path)?;
    // pdf-extract panics on some malformed files; a panic must not take down
    // the worker thread.
    let result = std::panic::catch_unwind(|| -> Option<String> {
        let doc = pdf_extract::Document::load_mem(&bytes).ok()?;
        if doc.is_encrypted() {
            return Some(String::new());
        }
        let mut text = String::new();
        let pages = doc.get_pages().len() as u32;
        for page in 1..=pages.min(MAX_PDF_PAGES) {
            let mut out = pdf_extract::PlainTextOutput::new(&mut text);
            if pdf_extract::output_doc_page(&doc, &mut out, page).is_err() {
                break;
            }
            if text.chars().count() >= MAX_CHARS {
                break;
            }
        }
        Some(text)
    });
    Ok(match result {
        Ok(Some(text)) => finish(text),
        Ok(None) | Err(_) => Extracted::NoText,
    })
}

fn docx_text(path: &Path) -> std::io::Result<Extracted> {
    let file = std::fs::File::open(path)?;
    let Ok(mut zip) = zip::ZipArchive::new(file) else { return Ok(Extracted::NoText) };
    let Ok(entry) = zip.by_name("word/document.xml") else { return Ok(Extracted::NoText) };
    let mut xml = String::new();
    if entry.take(MAX_DOCX_XML_BYTES).read_to_string(&mut xml).is_err() {
        return Ok(Extracted::NoText);
    }
    Ok(finish(xml_to_text(&xml)))
}

/// Strips tags from WordprocessingML, turning paragraph/line ends into
/// spaces and decoding the basic XML entities.
fn xml_to_text(xml: &str) -> String {
    let mut out = String::with_capacity(xml.len() / 4);
    let mut rest = xml;
    while let Some(lt) = rest.find('<') {
        out.push_str(&rest[..lt]);
        let Some(gt) = rest[lt..].find('>') else { break };
        let tag = &rest[lt + 1..lt + gt];
        if tag.starts_with("/w:p") || tag.starts_with("w:br") || tag.starts_with("w:tab") || tag.starts_with("/w:tc") {
            out.push(' ');
        }
        rest = &rest[lt + gt + 1..];
        if out.len() > MAX_CHARS * 8 {
            break;
        }
    }
    out.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn plain_text_latin1_fallback_and_clip() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.txt");
        std::fs::write(&p, b"Rechnung   Nr. 4711\r\n\r\nGr\xfc\xdfe").unwrap();
        assert_eq!(extract(&p, "txt", 0).unwrap(), Extracted::Text("Rechnung Nr. 4711 Grüße".into()));

        let long = dir.path().join("b.txt");
        std::fs::write(&long, "wort ".repeat(5000)).unwrap();
        let Extracted::Text(t) = extract(&long, "txt", 0).unwrap() else { panic!() };
        assert!(t.chars().count() <= MAX_CHARS);
    }

    #[test]
    fn docx_document_xml() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("v.docx");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&p).unwrap());
        zip.start_file("word/document.xml", zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(
            br#"<w:document><w:body><w:p><w:r><w:t>Mietvertrag</w:t></w:r></w:p><w:p><w:r><w:t>Laufzeit &amp; K&#252;ndigung</w:t></w:r></w:p></w:body></w:document>"#,
        )
        .unwrap();
        zip.finish().unwrap();
        let Extracted::Text(t) = extract(&p, "docx", 0).unwrap() else { panic!() };
        assert!(t.starts_with("Mietvertrag Laufzeit & K"), "{t}");
    }

    #[test]
    fn broken_files_do_not_panic() {
        let dir = tempfile::tempdir().unwrap();
        let pdf = dir.path().join("x.pdf");
        std::fs::write(&pdf, b"%PDF-1.4 garbage").unwrap();
        assert_eq!(extract(&pdf, "pdf", 16).unwrap(), Extracted::NoText);
        let docx = dir.path().join("x.docx");
        std::fs::write(&docx, b"PK no zip").unwrap();
        assert_eq!(extract(&docx, "docx", 9).unwrap(), Extracted::NoText);
        assert_eq!(extract(&docx, "doc", 9).unwrap(), Extracted::Unsupported);
    }
}
