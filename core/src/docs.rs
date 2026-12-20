//! Plain-text extraction from documents (PDF, Word, Excel, PowerPoint,
//! OpenDocument) for previews, and a temporary store for the results.
//!
//! Extraction is for reading, not fidelity: paragraphs, headings, table
//! rows and slide text come out as lines; layout, images and styling do
//! not. Every read is bounded, so a hostile file costs bounded time and
//! memory.

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// Documents larger than this are not opened.
pub const MAX_FILE_BYTES: u64 = 128 << 20;
/// Most bytes read from one part inside a zip container.
pub const MAX_PART_BYTES: u64 = 64 << 20;
/// Most text kept; the rest is cut with a note.
pub const MAX_TEXT_BYTES: usize = 4 << 20;

/// Extensions [`extract_text`] understands (lower case).
pub const DOC_EXTENSIONS: [&str; 9] = [
    "pdf", "docx", "xlsx", "pptx", "odt", "ods", "odp", "docm", "xlsm",
];

/// Whether `path` names a document by its extension.
pub fn is_document(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| DOC_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

fn invalid(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}

/// The text of the document at `path`.
pub fn extract_text(path: &Path) -> io::Result<String> {
    if fs::metadata(path)?.len() > MAX_FILE_BYTES {
        return Err(invalid(format!(
            "document larger than {} MiB",
            MAX_FILE_BYTES >> 20
        )));
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let mut text = match ext.as_str() {
        "pdf" => pdf_text(path)?,
        "docx" | "docm" => zip_text(path, &["word/document.xml"], &[])?,
        "xlsx" | "xlsm" => zip_text(path, &["xl/sharedStrings.xml"], &[])?,
        "pptx" => zip_text(path, &[], &["ppt/slides/slide"])?,
        "odt" | "ods" | "odp" => zip_text(path, &["content.xml"], &[])?,
        _ => return Err(invalid("not a supported document")),
    };
    if text.len() > MAX_TEXT_BYTES {
        let mut cut = MAX_TEXT_BYTES;
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        text.truncate(cut);
        text.push_str("\n… (cut: text is longer than 4 MiB)\n");
    }
    if text.trim().is_empty() {
        return Err(invalid("no text found (scanned pages or images only?)"));
    }
    Ok(text)
}

fn pdf_text(path: &Path) -> io::Result<String> {
    let pages = pdf_oxide::PdfDocument::open(path)
        .and_then(|doc| doc.page_count())
        .map_err(|e| invalid(format!("PDF: {e}")))?;
    let workers = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(pages.max(1));
    let chunk = pages.div_ceil(workers.max(1));
    // Pages are independent: each worker opens its own copy of the document
    // (a few milliseconds) and takes a run of `chunk` pages. The parser
    // panics on some malformed files; a panic only loses that worker's pages.
    let per_worker: Vec<Vec<(usize, String)>> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|w| scope.spawn(move || worker_pages(path, w * chunk, chunk, pages)))
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().unwrap_or_default())
            .collect()
    });
    let mut text = vec![String::new(); pages];
    for (page, t) in per_worker.into_iter().flatten() {
        text[page] = t;
    }
    Ok(text.concat())
}

/// The text of the `len` pages from `first` (fewer at the end).
fn worker_pages(path: &Path, first: usize, len: usize, pages: usize) -> Vec<(usize, String)> {
    let Ok(doc) = pdf_oxide::PdfDocument::open(path) else {
        return Vec::new();
    };
    (first..(first + len).min(pages))
        .filter_map(|page| {
            // Glyphs, not the library's layout analysis: that costs about
            // seven times as much and reading needs only lines and words.
            // A page without extractable text (images, odd fonts) is skipped.
            let chars = doc.extract_chars(page).ok()?;
            let mut text = String::new();
            glyph_lines(&chars, &mut text);
            Some((page, text))
        })
        .collect()
}

/// Appends a page of glyphs, in content order, as lines: a new line where
/// the baseline moves by more than half a font size, a space where the
/// gap to the previous glyph is over a fifth of one.
fn glyph_lines(chars: &[pdf_oxide::layout::TextChar], out: &mut String) {
    let mut prev: Option<&pdf_oxide::layout::TextChar> = None;
    for c in chars {
        if let Some(p) = prev {
            let size = c.font_size.max(1.0);
            if (c.origin_y - p.origin_y).abs() > size * 0.5 {
                out.push('\n');
            } else if c.origin_x - (p.origin_x + p.bbox.width) > size * 0.2
                && !c.char.is_whitespace()
                && !p.char.is_whitespace()
            {
                out.push(' ');
            }
        }
        out.push(c.char);
        prev = Some(c);
    }
    out.push('\n');
}

/// Text of the named parts, plus every part whose name starts with one of
/// `prefixes` (in natural order: slide2 before slide10).
fn zip_text(path: &Path, parts: &[&str], prefixes: &[&str]) -> io::Result<String> {
    let mut zip = zip::ZipArchive::new(File::open(path)?).map_err(|e| invalid(e.to_string()))?;
    let mut names: Vec<String> = parts.iter().map(|s| (*s).to_owned()).collect();
    for i in 0..zip.len() {
        if let Ok(f) = zip.by_index_raw(i) {
            let n = String::from_utf8_lossy(f.name_raw()).into_owned();
            if prefixes.iter().any(|p| n.starts_with(p)) && n.ends_with(".xml") {
                names.push(n);
            }
        }
    }
    names.sort_by_key(|n| natural_key(n));
    let mut out = String::new();
    for name in names {
        let mut part = match zip.by_name(&name) {
            Ok(p) => p,
            Err(_) if parts.contains(&name.as_str()) => {
                return Err(invalid(format!("missing {name}: not a valid document")));
            }
            Err(_) => continue,
        };
        let mut xml = String::new();
        part.by_ref()
            .take(MAX_PART_BYTES)
            .read_to_string(&mut xml)
            .map_err(|e| invalid(e.to_string()))?;
        out.push_str(&xml_text(&xml));
        if out.len() > MAX_TEXT_BYTES * 2 {
            break;
        }
    }
    Ok(out)
}

/// Sorts `slide2.xml` before `slide10.xml`.
fn natural_key(name: &str) -> (String, u64) {
    let digits: String = name.chars().filter(char::is_ascii_digit).collect();
    let stem: String = name.chars().filter(|c| !c.is_ascii_digit()).collect();
    (stem, digits.parse().unwrap_or(0))
}

/// The text of an XML document: tags dropped, entities decoded, a newline
/// after paragraphs, headings, breaks, table rows and list items, a tab
/// for tab stops.
pub fn xml_text(xml: &str) -> String {
    let mut out = String::with_capacity(xml.len() / 4);
    let mut rest = xml;
    while let Some(lt) = rest.find('<') {
        decode_entities(&rest[..lt], &mut out);
        let Some(gt) = rest[lt..].find('>') else {
            return out;
        };
        let tag = &rest[lt + 1..lt + gt];
        rest = &rest[lt + gt + 1..];
        if tag.starts_with(['!', '?']) {
            continue;
        }
        let closing = tag.starts_with('/');
        let name = tag
            .trim_start_matches('/')
            .split(|c: char| c.is_whitespace() || c == '/')
            .next()
            .unwrap_or("");
        let local = name.rsplit(':').next().unwrap_or(name);
        let self_closing = tag.ends_with('/');
        match local {
            "p" | "h" | "tr" | "row" | "si" | "li" | "title" if closing || self_closing => {
                out.push('\n')
            }
            "br" | "line-break" | "page" if !closing => out.push('\n'),
            "tab" if !closing => out.push('\t'),
            "c" | "tc" | "table-cell" if closing => out.push('\t'),
            _ => {}
        }
    }
    decode_entities(rest, &mut out);
    out
}

fn decode_entities(s: &str, out: &mut String) {
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let tail = &rest[amp..];
        let Some(semi) = tail.find(';').filter(|&i| i <= 10) else {
            out.push('&');
            rest = &tail[1..];
            continue;
        };
        let ent = &tail[1..semi];
        let ch = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => ent
                .strip_prefix("#x")
                .and_then(|h| u32::from_str_radix(h, 16).ok())
                .or_else(|| ent.strip_prefix('#').and_then(|d| d.parse().ok()))
                .and_then(char::from_u32),
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = &tail[semi + 1..];
            }
            None => {
                out.push('&');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
}

/// A directory of extracted texts, removed when the last clone is dropped.
#[derive(Debug, Clone)]
pub struct DocCache {
    inner: Arc<CacheInner>,
}

#[derive(Debug)]
struct CacheInner {
    dir: Mutex<Option<PathBuf>>,
    next: AtomicU64,
}

impl Drop for CacheInner {
    fn drop(&mut self) {
        if let Ok(dir) = self.dir.lock()
            && let Some(dir) = dir.as_ref()
        {
            let _ = fs::remove_dir_all(dir);
        }
    }
}

impl Default for DocCache {
    fn default() -> Self {
        DocCache::new()
    }
}

impl DocCache {
    /// An empty cache; nothing is created on disk until [`DocCache::store`].
    pub fn new() -> DocCache {
        DocCache {
            inner: Arc::new(CacheInner {
                dir: Mutex::new(None),
                next: AtomicU64::new(0),
            }),
        }
    }

    /// Writes `text` to a new file named after `original` and returns its
    /// path (so it can be opened like any text file).
    pub fn store(&self, original: &Path, text: &str) -> io::Result<PathBuf> {
        let mut guard = self
            .inner
            .dir
            .lock()
            .map_err(|_| invalid("cache poisoned"))?;
        if guard.is_none() {
            static CACHES: AtomicU64 = AtomicU64::new(0);
            let dir = std::env::temp_dir().join(format!(
                "farm-docs-{}-{}",
                std::process::id(),
                CACHES.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&dir)?;
            *guard = Some(dir);
        }
        let dir = guard.as_ref().ok_or_else(|| invalid("no cache dir"))?;
        let n = self.inner.next.fetch_add(1, Ordering::Relaxed);
        let stem = original
            .file_name()
            .map_or_else(|| "document".into(), |s| s.to_string_lossy().into_owned());
        let safe: String = stem
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || c == '.' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let path = dir.join(format!("{n}-{safe}.txt"));
        fs::write(&path, text)?;
        Ok(path)
    }
}
