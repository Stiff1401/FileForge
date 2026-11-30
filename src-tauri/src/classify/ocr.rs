//! Optional offline OCR via `Windows.Media.Ocr` for PDFs without a text
//! layer (scans). The first page is rendered with `Windows.Data.Pdf` and
//! recognised in the languages of the Windows user profile. Nothing leaves
//! the machine. On other systems OCR is unavailable.

use std::path::Path;

/// Whether OCR can run on this system (Windows with at least one OCR
/// language installed).
pub fn available() -> bool {
    imp::available()
}

/// Text of the first page of a PDF, or `None` if OCR is unavailable or found
/// nothing. `path` is the display path (`D:\…`, `\\server\share\…`).
pub fn pdf_first_page(path: &Path) -> Option<String> {
    imp::pdf_first_page(path)
}

#[cfg(windows)]
mod imp {
    use std::path::Path;

    use windows::core::HSTRING;
    use windows::Data::Pdf::{PdfDocument, PdfPageRenderOptions};
    use windows::Graphics::Imaging::BitmapDecoder;
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::StorageFile;
    use windows::Storage::Streams::InMemoryRandomAccessStream;
    use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};

    /// Rendered page width; well below OcrEngine.MaxImageDimension and
    /// enough for ~10 pt text.
    const RENDER_WIDTH: u32 = 2000;

    fn init_thread() {
        // Every worker thread needs WinRT; repeated calls just return S_FALSE.
        unsafe {
            let _ = RoInitialize(RO_INIT_MULTITHREADED);
        }
    }

    pub fn available() -> bool {
        init_thread();
        OcrEngine::TryCreateFromUserProfileLanguages().is_ok()
    }

    pub fn pdf_first_page(path: &Path) -> Option<String> {
        init_thread();
        let run = || -> windows::core::Result<String> {
            let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path.as_os_str()))?.join()?;
            let doc = PdfDocument::LoadFromFileAsync(&file)?.join()?;
            if doc.PageCount()? == 0 {
                return Ok(String::new());
            }
            let page = doc.GetPage(0)?;
            let options = PdfPageRenderOptions::new()?;
            options.SetDestinationWidth(RENDER_WIDTH)?;
            let stream = InMemoryRandomAccessStream::new()?;
            page.RenderWithOptionsToStreamAsync(&stream, &options)?.join()?;
            let decoder = BitmapDecoder::CreateAsync(&stream)?.join()?;
            let bitmap = decoder.GetSoftwareBitmapAsync()?.join()?;
            let engine = OcrEngine::TryCreateFromUserProfileLanguages()?;
            let result = engine.RecognizeAsync(&bitmap)?.join()?;
            Ok(result.Text()?.to_string())
        };
        run().ok().filter(|t| !t.trim().is_empty())
    }
}

#[cfg(not(windows))]
mod imp {
    use std::path::Path;

    pub fn available() -> bool {
        false
    }

    pub fn pdf_first_page(_path: &Path) -> Option<String> {
        None
    }
}

#[cfg(test)]
mod tests {
    #[test]
    #[cfg(not(windows))]
    fn unavailable_off_windows() {
        assert!(!super::available());
        assert_eq!(super::pdf_first_page(std::path::Path::new("x.pdf")), None);
    }
}
