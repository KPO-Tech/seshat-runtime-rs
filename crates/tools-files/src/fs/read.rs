//! `read_file`: text in its encoding, images for the model to see, PDF text (feature `pdf`), notebooks as cells,
//! binary files named; a re-read of an unchanged file answered shortly.

use std::collections::{HashMap, VecDeque};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;
use seshat_core_types::ImageSource;

use super::office::{self, OfficeKind};
use super::text::{FileStates, hash_of, not_found};
use crate::paths::{Target, blocking};
use seshat_agent_tools::{ToolContext, ToolOutput, TypedTool};

/// Arguments of `read_file`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ReadFileArgs {
    /// Path of the file, relative to the working directory.
    pub path: String,
    /// First line to read, counting from 1. Default: 1.
    pub offset: Option<usize>,
    /// How many lines to read. Default and maximum: 2000.
    pub limit: Option<usize>,
    /// For a PDF or a presentation: the pages (slides) to read, as `3`, `2-5` or `4-` (to the end). A long document is
    /// read in several calls: the answer says which pages to ask for next.
    pub pages: Option<String>,
}

/// How many files a [`ReadFile`] remembers having read.
const REMEMBERED: usize = 256;

/// Reads a file of the working directory: text as numbered lines, an image as an image, a PDF's text, a notebook's
/// cells. Clones share what was read, so a re-read of an unchanged file is answered shortly.
#[derive(Clone, Debug)]
pub struct ReadFile {
    /// The most lines one call returns, and the default.
    pub max_lines: usize,
    /// Longer lines are cut, with a marker.
    pub max_line_chars: usize,
    /// Larger files are refused.
    pub max_bytes: u64,
    /// Larger images are refused.
    pub max_image_bytes: u64,
    seen: Arc<Mutex<Seen>>,
    documents: Arc<Mutex<Documents>>,
    states: FileStates,
}

impl Default for ReadFile {
    fn default() -> Self {
        Self {
            max_lines: 2000,
            max_line_chars: 2000,
            max_bytes: 10 * 1024 * 1024,
            max_image_bytes: 5 * 1024 * 1024,
            seen: Arc::default(),
            documents: Arc::default(),
            states: FileStates::default(),
        }
    }
}

impl ReadFile {
    /// The tool with the default limits, telling the other file tools sharing `states` what the model saw.
    #[must_use]
    pub fn with_states(states: FileStates) -> Self {
        Self {
            states,
            ..Self::default()
        }
    }
}

/// The most characters of a document's pages one call returns.
const PAGE_CAP: usize = 120_000;

/// How many documents (a PDF, a deck...) a [`ReadFile`] keeps read.
const DOCUMENTS: usize = 8;

/// What a call asks for of a file: which pages, and which lines of the text.
#[derive(Clone, Copy)]
struct Window<'a> {
    pages: Option<&'a str>,
    offset: usize,
    limit: Option<usize>,
}

/// A document once read: the text of each page (a single part for a file without pages), kept between calls so a long
/// PDF is not read again for each batch of pages.
#[derive(Debug)]
struct Paged {
    parts: Vec<String>,
    /// One line about it, for the header of the answer.
    summary: String,
    /// Whether the parts are pages the model can ask for.
    has_pages: bool,
    /// The pages that are an image (a scan), by number from 1: the model is shown the image.
    #[cfg_attr(not(feature = "pdf"), allow(dead_code))]
    scanned: Vec<usize>,
}

/// The documents read last, the oldest first out, by the hash of the file's content.
#[derive(Debug, Default)]
struct Documents {
    entries: VecDeque<(u64, Arc<Paged>)>,
}

impl Documents {
    fn get(&self, hash: u64) -> Option<Arc<Paged>> {
        self.entries
            .iter()
            .find(|(candidate, _)| *candidate == hash)
            .map(|(_, document)| Arc::clone(document))
    }

    fn put(&mut self, hash: u64, document: Arc<Paged>) {
        self.entries.push_back((hash, document));
        while self.entries.len() > DOCUMENTS {
            self.entries.pop_front();
        }
    }
}

/// The first and last page of `spec` (`3`, `2-5`, `4-`) in a document of `count` pages, the last one cut to the end.
fn parse_pages(spec: &str, count: usize) -> Result<(usize, usize), String> {
    let spec = spec.trim();
    let number = |text: &str| {
        text.trim()
            .parse::<usize>()
            .ok()
            .filter(|number| *number >= 1)
            .ok_or_else(|| format!("`pages` is not a page or a range of pages: \"{spec}\" (use 3, 2-5 or 4-)"))
    };
    let (first, last) = match spec.split_once('-') {
        None => {
            let page = number(spec)?;
            (page, page)
        }
        Some((first, "")) => (number(first)?, count),
        Some((first, last)) => (number(first)?, number(last)?),
    };
    if first > count {
        return Err(format!("the document has {count} pages; page {first} is past its end"));
    }
    if last < first {
        return Err(format!("`pages` goes backwards: \"{spec}\""));
    }
    Ok((first, last.min(count)))
}

/// The last page of `first..=last` that fits under [`PAGE_CAP`] with the ones before it (the first is always taken).
fn reach(parts: &[String], first: usize, last: usize) -> usize {
    let mut used = 0;
    let mut reached = first - 1;
    for number in first..=last {
        let len = parts[number - 1].len();
        if reached >= first && used + len > PAGE_CAP {
            break;
        }
        used += len.min(PAGE_CAP);
        reached = number;
    }
    reached
}

/// The pages a call shows: all of a short document, else the ones `pages` asks for that fit; `None` if the request is
/// refused.
#[cfg(feature = "pdf")]
fn shown_pages(document: &Paged, window: Window) -> Option<(usize, usize)> {
    let count = document.parts.len();
    let total: usize = document.parts.iter().map(String::len).sum();
    if window.pages.is_none() && total <= PAGE_CAP {
        return Some((1, count));
    }
    let (first, last) = parse_pages(window.pages.unwrap_or("1-"), count).ok()?;
    Some((first, reach(&document.parts, first, last)))
}

/// How many scanned pages' images one call shows.
#[cfg(feature = "pdf")]
const PAGE_IMAGES: usize = 4;

/// The JPEG inside each of the scanned `pages` (numbers from 1), at most [`PAGE_IMAGES`] of them and `max_bytes` each,
/// and a note for each page whose image is not shown and why. A scan is nearly always one JPEG: that is what is
/// returned, as it is stored. Other formats (the pixels of a flate stream, JPEG 2000, fax) are named, not shown.
#[cfg(feature = "pdf")]
fn scanned_images(bytes: &[u8], pages: &[usize], max_bytes: u64) -> (Vec<(usize, Vec<u8>)>, Vec<String>) {
    let mut images = Vec::new();
    let mut notes = Vec::new();
    let Some(document) = std::panic::catch_unwind(|| lopdf::Document::load_mem(bytes))
        .ok()
        .and_then(Result::ok)
    else {
        notes.push("the images of the scanned pages could not be read".to_owned());
        return (images, notes);
    };
    let all = document.get_pages();
    for &page in pages {
        if images.len() >= PAGE_IMAGES {
            notes.push(format!(
                "page {page} and the scanned pages after it: images not shown, at most {PAGE_IMAGES} per call; ask for them with `pages`"
            ));
            break;
        }
        let Some(id) = u32::try_from(page).ok().and_then(|number| all.get(&number)) else {
            continue;
        };
        let found = document.get_page_images(*id).unwrap_or_default();
        // The largest image of the page is the scan.
        let Some(image) = found
            .iter()
            .max_by_key(|image| image.width.saturating_mul(image.height))
        else {
            notes.push(format!("page {page}: no image found in it"));
            continue;
        };
        let jpeg = image.filters.as_deref() == Some(&["DCTDecode".to_owned()][..]);
        if !jpeg {
            let format = image
                .filters
                .as_ref()
                .map_or_else(|| "raw pixels".to_owned(), |filters| filters.join("+"));
            notes.push(format!(
                "page {page}: its image is stored as {format}, which read_file cannot show"
            ));
        } else if image.content.len() as u64 > max_bytes {
            notes.push(format!(
                "page {page}: its image is {} bytes, more than the {max_bytes} bytes read_file sends",
                image.content.len()
            ));
        } else {
            images.push((page, image.content.to_vec()));
        }
    }
    (images, notes)
}

/// The last read of each file, the oldest first out.
#[derive(Debug, Default)]
struct Seen {
    reads: HashMap<PathBuf, LastRead>,
    order: VecDeque<PathBuf>,
}

#[derive(Debug, PartialEq, Eq)]
struct LastRead {
    offset: usize,
    limit: Option<usize>,
    pages: Option<String>,
    len: usize,
    hash: u64,
    /// The short answer was given: the next identical read gets the content again.
    answered_short: bool,
}

impl Seen {
    /// Whether `read` repeats the last read of `path` on the same content and the short answer is due; it is then
    /// given once.
    fn repeats(&mut self, path: &Path, read: &LastRead) -> bool {
        if let Some(last) = self.reads.get_mut(path)
            && !last.answered_short
            && *last == *read
        {
            last.answered_short = true;
            return true;
        }
        false
    }

    /// Remembers a successful read.
    fn record(&mut self, path: &Path, read: LastRead) {
        if self.reads.insert(path.to_path_buf(), read).is_none() {
            self.order.push_back(path.to_path_buf());
            while self.order.len() > REMEMBERED {
                if let Some(oldest) = self.order.pop_front() {
                    self.reads.remove(&oldest);
                }
            }
        }
    }
}

impl TypedTool for ReadFile {
    type Args = ReadFileArgs;

    fn name(&self) -> &'static str {
        "read_file"
    }

    fn read_only(&self) -> bool {
        true
    }

    fn description(&self) -> &'static str {
        "Read a file of the working directory. Text comes as numbered lines (number, tab, line; the numbers are not \
         part of the file); long files are read in parts with `offset` and `limit`. An image comes as an image you \
         can see; a PDF as its text, page by page (a long one, or a deck, is read with `pages`, as `3`, `2-5` or `4-`, and the answer says which pages to ask for next); a Word, Excel or PowerPoint file as Markdown (headings, tables, \
         sheets with their formulas, slides with their notes); a notebook as its cells and outputs. Other binary \
         files are named, not read."
    }

    async fn run(&self, args: ReadFileArgs, ctx: &ToolContext) -> ToolOutput {
        if let Err(refused) = self.states.ask_for(ctx, vec![(args.path.clone(), false)]).await {
            return refused;
        }
        let tool = self.clone();
        let root = ctx.working_dir.clone();
        blocking(move || match tool.states.resolve(&root, &args.path, false) {
            Ok(target) => tool.read(&target, args.offset.unwrap_or(1), args.limit, args.pages.as_deref()),
            Err(message) => ToolOutput::error(message),
        })
        .await
    }
}

/// What a file holds, from its first bytes (and its name, for a notebook).
#[derive(Debug, PartialEq, Eq)]
enum Kind {
    Text,
    Image {
        media_type: &'static str,
        name: &'static str,
    },
    Pdf,
    Notebook,
    /// A Word, Excel or `PowerPoint` file.
    Office(OfficeKind),
    Binary(&'static str),
}

impl Kind {
    fn of(bytes: &[u8], name: &str) -> Self {
        let starts = |magic: &[u8]| bytes.starts_with(magic);
        if starts(&[0xFF, 0xFE]) || starts(&[0xFE, 0xFF]) {
            return Self::Text;
        }
        if starts(b"\x89PNG\r\n\x1a\n") {
            return Self::Image {
                media_type: "image/png",
                name: "PNG",
            };
        }
        if starts(&[0xFF, 0xD8, 0xFF]) {
            return Self::Image {
                media_type: "image/jpeg",
                name: "JPEG",
            };
        }
        if starts(b"GIF87a") || starts(b"GIF89a") {
            return Self::Image {
                media_type: "image/gif",
                name: "GIF",
            };
        }
        if starts(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
            return Self::Image {
                media_type: "image/webp",
                name: "WebP",
            };
        }
        if starts(b"%PDF-") {
            return Self::Pdf;
        }
        if name.to_ascii_lowercase().ends_with(".ipynb") && bytes.trim_ascii_start().starts_with(b"{") {
            return Self::Notebook;
        }
        if let Some(kind) = office::kind_of(bytes) {
            return Self::Office(kind);
        }
        if bytes[..bytes.len().min(8192)].contains(&0) {
            return Self::Binary(binary_name(bytes));
        }
        Self::Text
    }
}

/// What a binary file is, from its magic.
fn binary_name(bytes: &[u8]) -> &'static str {
    let starts = |magic: &[u8]| bytes.starts_with(magic);
    let within = |needle: &[u8]| {
        bytes[..bytes.len().min(4096)]
            .windows(needle.len())
            .any(|w| w == needle)
    };
    if starts(b"PK\x03\x04") {
        return if within(b"word/") {
            "a Word document (DOCX)"
        } else if within(b"xl/") {
            "an Excel workbook (XLSX)"
        } else if within(b"ppt/") {
            "a PowerPoint presentation (PPTX)"
        } else {
            "a ZIP archive"
        };
    }
    let known: &[(&[u8], &str)] = &[
        (&[0x1F, 0x8B], "a gzip archive"),
        (b"7z\xBC\xAF\x27\x1C", "a 7z archive"),
        (b"Rar!", "a RAR archive"),
        (b"SQLite format 3\0", "an SQLite database"),
        (b"\x7FELF", "an ELF executable"),
        (b"MZ", "a Windows executable or library"),
        (&[0xCF, 0xFA, 0xED, 0xFE], "a Mach-O executable"),
        (&[0xCA, 0xFE, 0xBA, 0xBE], "a Mach-O or Java class file"),
        (b"\0asm", "a WebAssembly module"),
        (&[0xD0, 0xCF, 0x11, 0xE0], "an old Office document (DOC, XLS or PPT)"),
        (b"ID3", "an MP3 audio file"),
        (b"OggS", "an Ogg audio or video file"),
        (b"fLaC", "a FLAC audio file"),
        (&[0x1A, 0x45, 0xDF, 0xA3], "a Matroska or WebM video"),
        (b"BM", "a BMP image (only PNG, JPEG, GIF and WebP are shown)"),
        (b"II*\0", "a TIFF image (only PNG, JPEG, GIF and WebP are shown)"),
        (b"MM\0*", "a TIFF image (only PNG, JPEG, GIF and WebP are shown)"),
        (&[0, 0, 1, 0], "an icon (only PNG, JPEG, GIF and WebP are shown)"),
    ];
    if let Some((_, name)) = known.iter().find(|(magic, _)| starts(magic)) {
        return name;
    }
    if starts(b"RIFF") {
        return match bytes.get(8..12) {
            Some(b"WAVE") => "a WAV audio file",
            Some(b"AVI ") => "an AVI video",
            _ => "a RIFF file",
        };
    }
    if bytes.get(4..8) == Some(b"ftyp") {
        return "an MP4 or QuickTime video";
    }
    if bytes.get(257..262) == Some(b"ustar") {
        return "a tar archive";
    }
    "a binary file"
}

/// The width and height an image's header gives.
fn dimensions(bytes: &[u8], media_type: &str) -> Option<(u32, u32)> {
    let be16 = |at: usize| Some(u32::from(u16::from_be_bytes(bytes.get(at..at + 2)?.try_into().ok()?)));
    let le16 = |at: usize| Some(u32::from(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?)));
    let le24 = |at: usize| {
        let b = bytes.get(at..at + 3)?;
        Some(u32::from(b[0]) | u32::from(b[1]) << 8 | u32::from(b[2]) << 16)
    };
    match media_type {
        "image/png" => Some((
            u32::from_be_bytes(bytes.get(16..20)?.try_into().ok()?),
            u32::from_be_bytes(bytes.get(20..24)?.try_into().ok()?),
        )),
        "image/gif" => Some((le16(6)?, le16(8)?)),
        "image/webp" => match bytes.get(12..16)? {
            b"VP8 " => Some((le16(26)? & 0x3FFF, le16(28)? & 0x3FFF)),
            b"VP8L" => {
                let b = bytes.get(21..25)?;
                let width = 1 + (u32::from(b[0]) | (u32::from(b[1]) & 0x3F) << 8);
                let height = 1 + (u32::from(b[1]) >> 6 | u32::from(b[2]) << 2 | (u32::from(b[3]) & 0x0F) << 10);
                Some((width, height))
            }
            b"VP8X" => Some((1 + le24(24)?, 1 + le24(27)?)),
            _ => None,
        },
        "image/jpeg" => {
            // Segments follow the start marker; a start-of-frame one holds the size.
            let mut at = 2;
            loop {
                if *bytes.get(at)? != 0xFF {
                    return None;
                }
                let marker = *bytes.get(at + 1)?;
                if marker == 0xFF {
                    at += 1;
                    continue;
                }
                if (0xC0..=0xCF).contains(&marker) && ![0xC4, 0xC8, 0xCC].contains(&marker) {
                    return Some((be16(at + 7)?, be16(at + 5)?));
                }
                at += 2 + usize::try_from(be16(at + 2)?).ok()?;
            }
        }
        _ => None,
    }
}

/// The text of `bytes` and, when it is not UTF-8, the encoding it was read as.
fn decode(bytes: &[u8]) -> (String, Option<&'static str>) {
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return (String::from_utf8_lossy(rest).into_owned(), None);
    }
    let utf16 = |rest: &[u8], unit: fn([u8; 2]) -> u16| {
        let units = rest.chunks_exact(2).map(|pair| unit([pair[0], pair[1]]));
        char::decode_utf16(units)
            .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect::<String>()
    };
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        return (utf16(rest, u16::from_le_bytes), Some("UTF-16 LE"));
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return (utf16(rest, u16::from_be_bytes), Some("UTF-16 BE"));
    }
    match std::str::from_utf8(bytes) {
        Ok(text) => (text.to_owned(), None),
        Err(_) => (
            bytes.iter().map(|&b| windows_1252(b)).collect(),
            Some("Windows-1252 (it is not UTF-8)"),
        ),
    }
}

/// One byte of Windows-1252: Latin-1, with the printable characters it puts in 0x80-0x9F.
fn windows_1252(byte: u8) -> char {
    const HIGH: [u16; 32] = [
        0x20AC, 0x81, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039, 0x0152, 0x8D,
        0x017D, 0x8F, 0x90, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0x02DC, 0x2122, 0x0161, 0x203A,
        0x0153, 0x9D, 0x017E, 0x0178,
    ];
    if (0x80..0xA0).contains(&byte) {
        char::from_u32(u32::from(HIGH[usize::from(byte - 0x80)])).unwrap_or(char::REPLACEMENT_CHARACTER)
    } else {
        char::from(byte)
    }
}

/// A notebook's cells as text: each cell's kind and number, its source, then its outputs. `None` when it is not
/// a notebook after all.
fn notebook_text(bytes: &[u8]) -> Option<(String, usize)> {
    let notebook: Value = serde_json::from_slice(bytes).ok()?;
    let cells = notebook["cells"].as_array()?;
    let joined = |value: &Value| match value {
        Value::Array(parts) => parts.iter().filter_map(Value::as_str).collect::<String>(),
        Value::String(text) => text.clone(),
        _ => String::new(),
    };
    let mut text = String::new();
    for (index, cell) in cells.iter().enumerate() {
        let kind = cell["cell_type"].as_str().unwrap_or("cell");
        let _ = writeln!(text, "[cell {}, {kind}]", index + 1);
        let source = joined(&cell["source"]);
        let _ = writeln!(text, "{}", source.trim_end());
        for output in cell["outputs"].as_array().into_iter().flatten() {
            match output["output_type"].as_str() {
                Some("stream") => {
                    let _ = writeln!(text, "[output]\n{}", joined(&output["text"]).trim_end());
                }
                Some("error") => {
                    let _ = writeln!(
                        text,
                        "[error] {}: {}",
                        output["ename"].as_str().unwrap_or_default(),
                        output["evalue"].as_str().unwrap_or_default()
                    );
                }
                _ => {
                    let data = &output["data"];
                    let plain = joined(&data["text/plain"]);
                    if !plain.is_empty() {
                        let _ = writeln!(text, "[output]\n{}", plain.trim_end());
                    }
                    let others: Vec<&str> = data
                        .as_object()
                        .into_iter()
                        .flat_map(|map| map.keys())
                        .map(String::as_str)
                        .filter(|kind| *kind != "text/plain")
                        .collect();
                    if !others.is_empty() {
                        let _ = writeln!(text, "[output not shown: {}]", others.join(", "));
                    }
                }
            }
        }
    }
    Some((text, cells.len()))
}

/// What a PDF's pages hold, as `read_file` shows them.
#[cfg(feature = "pdf")]
struct PdfText {
    /// Each page, after its `[page n]` line.
    parts: Vec<String>,
    pages: usize,
    /// Pages whose content is an image: their text, if any, is the layer under it.
    scanned: usize,
    /// Their numbers, from 1.
    scanned_pages: Vec<usize>,
    any: bool,
}

/// What a PDF holds, as `read_file` shows it: each page as Markdown (tables, headings, columns), a scanned page by its
/// text layer or said to have none.
#[cfg(feature = "pdf")]
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct PdfPages {
    /// The pages, each after a `[page n]` line.
    pub text: String,
    /// How many pages it has.
    pub pages: usize,
    /// How many of them are scanned (an image).
    pub scanned: usize,
    /// Whether any page has text.
    pub has_text: bool,
}

/// The pages of the PDF in `bytes`, read as `read_file` reads a PDF file (for a PDF that comes from elsewhere, the web).
///
/// # Errors
///
/// What made the file unreadable.
#[cfg(feature = "pdf")]
pub fn pdf_markdown(bytes: &[u8]) -> Result<PdfPages, String> {
    let read = pdf_text(bytes)?;
    Ok(PdfPages {
        text: read.parts.concat(),
        pages: read.pages,
        scanned: read.scanned,
        has_text: read.any,
    })
}

/// The text layer of each page, from `pdf-extract`; it panics on some damaged files, and a panic is a file it could
/// not read.
#[cfg(feature = "pdf")]
fn text_layers(bytes: &[u8]) -> Result<Vec<String>, String> {
    std::panic::catch_unwind(|| pdf_extract::extract_text_from_mem_by_pages(bytes))
        .map_err(|_| "its structure could not be read".to_owned())?
        .map_err(|error| error.to_string())
}

/// A PDF's pages: as Markdown from `pdf-inspector` (tables, headings, columns), and, for a page it finds scanned, the
/// text layer under the image from `pdf-extract`, which `pdf-inspector` leaves out. When `pdf-inspector` cannot read
/// the file, `pdf-extract` reads it all.
#[cfg(feature = "pdf")]
fn pdf_text(bytes: &[u8]) -> Result<PdfText, String> {
    let inspected = std::panic::catch_unwind(|| pdf_inspector::extract_pages_markdown_mem(bytes, None))
        .ok()
        .and_then(Result::ok);
    assemble(bytes, inspected)
}

/// The pages of `bytes` from what `pdf-inspector` gave, or from `pdf-extract` alone when it gave nothing.
#[cfg(feature = "pdf")]
fn assemble(bytes: &[u8], inspected: Option<pdf_inspector::PagesExtractionResult>) -> Result<PdfText, String> {
    let Some(inspected) = inspected else {
        let layers = text_layers(bytes)?;
        let mut parts = Vec::with_capacity(layers.len());
        let mut any = false;
        for (index, page) in layers.iter().enumerate() {
            let page = page.trim();
            any |= !page.is_empty();
            parts.push(format!("[page {}]\n{page}\n", index + 1));
        }
        return Ok(PdfText {
            parts,
            pages: layers.len(),
            scanned: 0,
            scanned_pages: Vec::new(),
            any,
        });
    };
    let scanned = inspected.pages.iter().filter(|page| page.needs_ocr).count();
    // Read only when a page needs it; a file `pdf-extract` cannot read leaves those pages without text.
    let layers = if scanned > 0 {
        text_layers(bytes).unwrap_or_default()
    } else {
        Vec::new()
    };
    let mut parts = Vec::with_capacity(inspected.pages.len());
    let mut scanned_pages = Vec::new();
    let mut any = false;
    for page in &inspected.pages {
        let number = page.page + 1;
        if page.needs_ocr {
            scanned_pages.push(usize::try_from(number).unwrap_or(0));
            let layer = usize::try_from(page.page)
                .ok()
                .and_then(|index| layers.get(index))
                .map_or("", |layer| layer.trim());
            if layer.is_empty() {
                parts.push(format!("[page {number}, scanned, no text]\n"));
            } else {
                any = true;
                parts.push(format!("[page {number}, scanned: its text layer]\n{layer}\n"));
            }
        } else {
            let markdown = page.markdown.trim();
            any |= !markdown.is_empty();
            parts.push(format!("[page {number}]\n{markdown}\n"));
        }
    }
    Ok(PdfText {
        parts,
        pages: inspected.pages.len(),
        scanned,
        scanned_pages,
        any,
    })
}

impl ReadFile {
    fn read(&self, target: &Target, offset: usize, limit: Option<usize>, pages: Option<&str>) -> ToolOutput {
        let shown = target.shown();
        if let Err(refused) = self.states.reach(&target.root, &target.path, &shown) {
            return ToolOutput::error(refused);
        }
        let metadata = match std::fs::metadata(&target.path) {
            Ok(metadata) => metadata,
            Err(error) => return not_found(&shown, &error),
        };
        if metadata.is_dir() {
            return ToolOutput::error(format!("`{shown}` is a directory; use list_dir to see what it holds"));
        }
        if metadata.len() > self.max_bytes {
            return ToolOutput::error(format!(
                "`{shown}` is {} bytes, more than the {} bytes read_file reads",
                metadata.len(),
                self.max_bytes
            ));
        }
        let bytes = match std::fs::read(&target.path) {
            Ok(bytes) => bytes,
            Err(error) => return ToolOutput::error(format!("`{shown}` could not be read: {error}")),
        };
        if offset == 0 || limit == Some(0) {
            return ToolOutput::error("`offset` counts from 1 and `limit` must be at least 1");
        }
        let read = LastRead {
            offset,
            limit,
            pages: pages.map(str::to_owned),
            len: bytes.len(),
            hash: hash_of(&bytes),
            answered_short: false,
        };
        let seen = || self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        if seen().repeats(&target.path, &read) {
            self.states.saw(&target.path, &bytes);
            return ToolOutput::text(format!(
                "`{shown}` has not changed since you read it with the same offset and limit: its content is in that \
                 earlier result. If you no longer have it, read it again."
            ));
        }
        let window = Window { pages, offset, limit };
        let output = match Kind::of(&bytes, &shown) {
            Kind::Text => {
                let (text, encoding) = decode(&bytes);
                let header = encoding.map(|encoding| format!("read as {encoding}"));
                self.numbered(&shown, &text, offset, limit, header)
            }
            Kind::Image { media_type, name } => self.image(&shown, &bytes, media_type, name),
            Kind::Notebook => match notebook_text(&bytes) {
                Some((text, cells)) => {
                    self.numbered(&shown, &text, offset, limit, Some(format!("notebook, {cells} cells")))
                }
                None => self.numbered(&shown, &decode(&bytes).0, offset, limit, None),
            },
            Kind::Pdf => self.pdf(&shown, &bytes, read.hash, window),
            Kind::Office(kind) => self.office(&shown, &bytes, kind, read.hash, window),
            Kind::Binary(name) => ToolOutput::error(format!(
                "`{shown}` is {name} ({} bytes); read_file reads text, images, PDF, Word, Excel, PowerPoint and notebooks",
                bytes.len()
            )),
        };
        if !output.is_error {
            seen().record(&target.path, read);
            self.states.saw(&target.path, &bytes);
        }
        output
    }

    fn image(&self, shown: &str, bytes: &[u8], media_type: &str, name: &str) -> ToolOutput {
        let size = dimensions(bytes, media_type).map_or_else(String::new, |(w, h)| format!(", {w}x{h}"));
        let line = format!("`{shown}`: {name} image{size}, {} bytes", bytes.len());
        if bytes.len() as u64 > self.max_image_bytes {
            return ToolOutput::error(format!(
                "{line}: more than the {} bytes read_file sends",
                self.max_image_bytes
            ));
        }
        ToolOutput::text(line).with_image(ImageSource::Base64 {
            media_type: media_type.to_owned(),
            data: STANDARD.encode(bytes),
        })
    }

    #[cfg(feature = "pdf")]
    fn pdf(&self, shown: &str, bytes: &[u8], hash: u64, window: Window) -> ToolOutput {
        let document = self.document(hash, || match pdf_text(bytes) {
            Ok(pdf) if !pdf.any => Err(format!(
                "`{shown}` is a PDF of {} pages with no text in it (a scan?): read_file does not read the text of \
                 images",
                pdf.pages
            )),
            Ok(pdf) => {
                let mut summary = format!("PDF, {} pages", pdf.pages);
                if pdf.scanned > 0 {
                    let _ = write!(
                        summary,
                        ", {} scanned (their text is the layer under the image, if any)",
                        pdf.scanned
                    );
                }
                Ok(Paged {
                    parts: pdf.parts,
                    summary,
                    has_pages: true,
                    scanned: pdf.scanned_pages,
                })
            }
            Err(why) => Err(format!("`{shown}` could not be read as a PDF: {why}")),
        });
        match document {
            Ok(document) => {
                let output = self.paged(shown, &document, window);
                if output.is_error {
                    return output;
                }
                self.with_scanned_images(output, &document, bytes, window)
            }
            Err(message) => ToolOutput::error(message),
        }
    }

    /// The answer, and after it the image of each scanned page it shows (the JPEG inside the page), so the model can
    /// read what the text layer does not hold.
    #[cfg(feature = "pdf")]
    fn with_scanned_images(&self, output: ToolOutput, document: &Paged, bytes: &[u8], window: Window) -> ToolOutput {
        let Some((first, last)) = shown_pages(document, window) else {
            return output;
        };
        let wanted: Vec<usize> = document
            .scanned
            .iter()
            .copied()
            .filter(|page| (first..=last).contains(page))
            .collect();
        if wanted.is_empty() {
            return output;
        }
        let (images, notes) = scanned_images(bytes, &wanted, self.max_image_bytes);
        let mut text = output.text_content();
        if !images.is_empty() {
            let numbers: Vec<String> = images.iter().map(|(page, _)| page.to_string()).collect();
            let _ = write!(text, "\n[the image of page {} follows]", numbers.join(", "));
        }
        for note in notes {
            let _ = write!(text, "\n[{note}]");
        }
        let mut answer = ToolOutput::text(text);
        for (_, data) in images {
            answer = answer.with_image(ImageSource::Base64 {
                media_type: "image/jpeg".to_owned(),
                data: STANDARD.encode(data),
            });
        }
        answer
    }

    #[cfg(not(feature = "pdf"))]
    #[allow(clippy::unused_self)] // The same signature as with the feature.
    fn pdf(&self, shown: &str, bytes: &[u8], _hash: u64, _window: Window) -> ToolOutput {
        ToolOutput::error(format!(
            "`{shown}` is a PDF ({} bytes); this build of read_file does not read PDF (feature `pdf`)",
            bytes.len()
        ))
    }

    fn office(&self, shown: &str, bytes: &[u8], kind: OfficeKind, hash: u64, window: Window) -> ToolOutput {
        let document = self.document(hash, || match office::read(kind, bytes) {
            Ok(office) if office.text.is_empty() => {
                Err(format!("`{shown}` is a {} with no text in it", office.summary))
            }
            Ok(office) if office.pages.is_empty() => Ok(Paged {
                parts: vec![office.text],
                summary: office.summary,
                has_pages: false,
                scanned: Vec::new(),
            }),
            Ok(office) => Ok(Paged {
                parts: office.pages,
                summary: office.summary,
                has_pages: true,
                scanned: Vec::new(),
            }),
            Err(why) => Err(format!("`{shown}` could not be read: {why}")),
        });
        match document {
            Ok(document) => self.paged(shown, &document, window),
            Err(message) => ToolOutput::error(message),
        }
    }

    /// The document of the file with this content: from what was read before, or built now and kept.
    fn document(&self, hash: u64, build: impl FnOnce() -> Result<Paged, String>) -> Result<Arc<Paged>, String> {
        let cache = || self.documents.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(document) = cache().get(hash) {
            return Ok(document);
        }
        let document = Arc::new(build()?);
        cache().put(hash, Arc::clone(&document));
        Ok(document)
    }

    /// A document as the model reads it: short ones as numbered lines, as any text; long ones, or when `pages` asks,
    /// by page, at most [`PAGE_CAP`] characters at a time, stopping at a page boundary and saying where to go on.
    fn paged(&self, shown: &str, document: &Paged, window: Window) -> ToolOutput {
        let Window { pages, offset, limit } = window;
        if !document.has_pages {
            if pages.is_some() {
                return ToolOutput::error(format!(
                    "`{shown}` has no pages: `pages` is for a PDF or a presentation; read it with `offset` and `limit`"
                ));
            }
            return self.numbered(
                shown,
                &document.parts.concat(),
                offset,
                limit,
                Some(document.summary.clone()),
            );
        }
        let count = document.parts.len();
        let total: usize = document.parts.iter().map(String::len).sum();
        if pages.is_none() && total <= PAGE_CAP {
            return self.numbered(
                shown,
                &document.parts.concat(),
                offset,
                limit,
                Some(document.summary.clone()),
            );
        }
        let (first, last) = match parse_pages(pages.unwrap_or("1-"), count) {
            Ok(range) => range,
            Err(why) => return ToolOutput::error(format!("`{shown}`: {why}")),
        };
        let reached = reach(&document.parts, first, last);
        let mut text = String::new();
        let mut cut = false;
        for part in &document.parts[first - 1..reached] {
            if part.len() > PAGE_CAP {
                let end = part.char_indices().nth(PAGE_CAP).map_or(part.len(), |(index, _)| index);
                text.push_str(&part[..end]);
                cut = true;
            } else {
                text.push_str(part);
            }
        }
        let mut out = format!(
            "[{}; pages {first}-{reached} of {count}]\n{}",
            document.summary,
            text.trim_end()
        );
        if cut {
            let _ = write!(
                out,
                "\n[page {reached} is longer than {PAGE_CAP} characters: the rest of it is not shown]"
            );
        }
        if reached < last {
            let _ = write!(out, "\n[read on with pages \"{}-\"]", reached + 1);
        }
        ToolOutput::text(out)
    }

    /// `text` as numbered lines from `offset`, at most `limit` of them, after a `[header]` line when there is one.
    fn numbered(
        &self,
        shown: &str,
        text: &str,
        offset: usize,
        limit: Option<usize>,
        header: Option<String>,
    ) -> ToolOutput {
        if text.is_empty() {
            return ToolOutput::text(format!("(`{shown}` is empty)"));
        }
        let limit = limit.unwrap_or(self.max_lines).min(self.max_lines);
        let total = text.split_inclusive('\n').count();
        if offset > total {
            return ToolOutput::error(format!(
                "`{shown}` has {total} lines; `offset` {offset} is past its end"
            ));
        }
        let mut out = String::new();
        if let Some(header) = header {
            let _ = writeln!(out, "[{header}]");
        }
        let mut last = offset - 1;
        for (index, line) in text.split_inclusive('\n').enumerate().skip(offset - 1).take(limit) {
            let line = line.trim_end_matches('\n').trim_end_matches('\r');
            last = index + 1;
            let _ = write!(out, "{last:>6}\t");
            match line.char_indices().nth(self.max_line_chars) {
                Some((cut, _)) => {
                    let _ = writeln!(
                        out,
                        "{}... [line cut at {} characters]",
                        &line[..cut],
                        self.max_line_chars
                    );
                }
                None => {
                    let _ = writeln!(out, "{line}");
                }
            }
        }
        if offset > 1 || last < total {
            let _ = write!(out, "[lines {offset}-{last} of {total}");
            if last < total {
                let _ = write!(out, "; read on with offset {}", last + 1);
            }
            out.push(']');
        }
        ToolOutput::text(out.trim_end().to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::{Kind, binary_name, decode, dimensions, windows_1252};

    /// A PDF of one page per entry of `filters`, each page holding one image stored with that filter.
    #[cfg(feature = "pdf")]
    fn pdf_of_images(filters: &[&str], data: &[u8]) -> Vec<u8> {
        let count = filters.len();
        let mut objects: Vec<Vec<u8>> = Vec::new();
        objects.push(b"<< /Type /Catalog /Pages 2 0 R >>".to_vec());
        let kids: Vec<String> = (0..count).map(|index| format!("{} 0 R", 3 + index * 2)).collect();
        objects.push(format!("<< /Type /Pages /Kids [{}] /Count {count} >>", kids.join(" ")).into_bytes());
        for (index, filter) in filters.iter().enumerate() {
            let image = 4 + index * 2;
            objects.push(
                format!(
                    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources << /XObject << /Im0 {image} 0 R >> >> >>"
                )
                .into_bytes(),
            );
            let mut stream = format!(
                "<< /Type /XObject /Subtype /Image /Width 10 /Height 10 /ColorSpace /DeviceRGB /BitsPerComponent 8 \
                 /Filter /{filter} /Length {} >>\nstream\n",
                data.len()
            )
            .into_bytes();
            stream.extend_from_slice(data);
            stream.extend_from_slice(b"\nendstream");
            objects.push(stream);
        }
        let mut pdf = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::new();
        for (index, object) in objects.iter().enumerate() {
            offsets.push(pdf.len());
            pdf.extend_from_slice(format!("{} 0 obj\n", index + 1).as_bytes());
            pdf.extend_from_slice(object);
            pdf.extend_from_slice(b"\nendobj\n");
        }
        let xref = pdf.len();
        pdf.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
        for offset in offsets {
            pdf.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
        }
        pdf.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
                objects.len() + 1
            )
            .as_bytes(),
        );
        pdf
    }

    #[cfg(feature = "pdf")]
    #[test]
    fn the_jpeg_of_a_scanned_page_is_returned_as_stored() {
        let jpeg = [0xFF, 0xD8, 0xFF, 0xE0, 1, 2, 3, 4, 0xFF, 0xD9];
        let pdf = pdf_of_images(&["DCTDecode", "DCTDecode"], &jpeg);
        let (images, notes) = super::scanned_images(&pdf, &[1, 2], 1_000_000);
        assert_eq!(images, vec![(1, jpeg.to_vec()), (2, jpeg.to_vec())]);
        assert!(notes.is_empty(), "{notes:?}");
    }

    #[cfg(feature = "pdf")]
    #[test]
    fn an_image_that_cannot_be_shown_is_named_with_the_reason() {
        let pdf = pdf_of_images(&["CCITTFaxDecode", "DCTDecode"], b"not really an image, just bytes");
        let (images, notes) = super::scanned_images(&pdf, &[1, 2], 1_000_000);
        assert_eq!(images.len(), 1);
        assert_eq!(images[0].0, 2);
        assert_eq!(notes.len(), 1);
        assert!(
            notes[0].starts_with("page 1: its image is stored as CCITTFaxDecode"),
            "{notes:?}"
        );
        let (images, notes) = super::scanned_images(&pdf, &[2], 4);
        assert!(images.is_empty());
        assert!(notes[0].contains("more than the 4 bytes"), "{notes:?}");
        let (images, notes) = super::scanned_images(b"%PDF-1.4 nothing", &[1], 1_000);
        assert!(images.is_empty() && notes[0].contains("could not be read"), "{notes:?}");
    }

    #[test]
    fn windows_1252_has_its_own_high_characters() {
        assert_eq!(windows_1252(0x80), '€');
        assert_eq!(windows_1252(0x92), '\u{2019}');
        assert_eq!(windows_1252(0xE9), 'é');
        assert_eq!(windows_1252(0x81), '\u{81}');
        assert_eq!(windows_1252(b'a'), 'a');
    }

    #[test]
    fn encodings_are_told_apart() {
        assert_eq!(decode(b"plain"), ("plain".to_owned(), None));
        assert_eq!(decode(b"\xEF\xBB\xBFbom"), ("bom".to_owned(), None));
        assert_eq!(
            decode(b"caf\xE9"),
            ("café".to_owned(), Some("Windows-1252 (it is not UTF-8)"))
        );
        assert_eq!(decode(b"\xFF\xFEh\0i\0"), ("hi".to_owned(), Some("UTF-16 LE")));
        assert_eq!(decode(b"\xFE\xFF\0h\0i"), ("hi".to_owned(), Some("UTF-16 BE")));
    }

    #[test]
    fn binary_files_are_named_by_their_magic() {
        let zip = |inside: &[u8]| [b"PK\x03\x04\0\0".as_slice(), inside].concat();
        assert_eq!(binary_name(&zip(b"word/document.xml")), "a Word document (DOCX)");
        assert_eq!(binary_name(&zip(b"xl/workbook.xml")), "an Excel workbook (XLSX)");
        assert_eq!(binary_name(&zip(b"a.txt")), "a ZIP archive");
        assert_eq!(binary_name(b"SQLite format 3\0..."), "an SQLite database");
        assert_eq!(binary_name(b"\x7FELF\x02\x01"), "an ELF executable");
        assert_eq!(binary_name(b"\0\0\0\x20ftypisom"), "an MP4 or QuickTime video");
        assert_eq!(binary_name(b"RIFF\0\0\0\0WAVEfmt "), "a WAV audio file");
        let mut tar = vec![0_u8; 300];
        tar[257..262].copy_from_slice(b"ustar");
        assert_eq!(binary_name(&tar), "a tar archive");
        assert_eq!(binary_name(b"\x01\x02\0\x03"), "a binary file");
    }

    #[test]
    fn kinds_come_from_the_bytes() {
        assert_eq!(Kind::of(b"%PDF-1.7\n", "x.txt"), Kind::Pdf);
        assert_eq!(Kind::of(b"  {\"cells\": []}", "a.IPYNB"), Kind::Notebook);
        assert_eq!(Kind::of(b"{\"cells\": []}", "a.json"), Kind::Text);
        assert_eq!(
            Kind::of(b"\xFF\xFEh\0", "a.txt"),
            Kind::Text,
            "UTF-16 has zeros, and is text"
        );
        assert_eq!(Kind::of(b"a\0b", "a.txt"), Kind::Binary("a binary file"));
        assert!(matches!(
            Kind::of(b"GIF89a\x02\0\x03\0", "a.bin"),
            Kind::Image { name: "GIF", .. }
        ));
    }

    /// When `pdf-inspector` gives nothing, `pdf-extract` reads every page.
    #[cfg(feature = "pdf")]
    #[test]
    fn without_the_inspector_the_text_layer_is_read() {
        use std::fmt::Write as _;

        let stream = "BT /F1 24 Tf 72 720 Td (Fallback text) Tj ET";
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
            "<< /Type /Pages /Kids [4 0 R] /Count 1 >>".to_owned(),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_owned(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 3 0 R >> >> /Contents 5 0 R >>"
                .to_owned(),
            format!("<< /Length {} >>\nstream\n{stream}\nendstream", stream.len()),
        ];
        let mut pdf = String::from("%PDF-1.4\n");
        let mut offsets = Vec::new();
        for (index, object) in objects.iter().enumerate() {
            offsets.push(pdf.len());
            let _ = write!(pdf, "{} 0 obj\n{object}\nendobj\n", index + 1);
        }
        let xref = pdf.len();
        let _ = write!(pdf, "xref\n0 6\n0000000000 65535 f \n");
        for offset in offsets {
            let _ = writeln!(pdf, "{offset:010} 00000 n ");
        }
        let _ = write!(pdf, "trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n");
        let read = super::assemble(pdf.as_bytes(), None).unwrap();
        assert_eq!((read.pages, read.scanned, read.any), (1, 0, true));
        let text = read.parts.concat();
        assert!(
            text.starts_with(
                "[page 1]
Fallback text"
            ),
            "{text}"
        );
        assert!(super::assemble(b"%PDF-1.4 nothing", None).is_err());
    }

    #[test]
    fn image_sizes_come_from_their_headers() {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend_from_slice(&640_u32.to_be_bytes());
        png.extend_from_slice(&480_u32.to_be_bytes());
        assert_eq!(dimensions(&png, "image/png"), Some((640, 480)));
        assert_eq!(dimensions(b"GIF89a\x20\x03\x58\x02", "image/gif"), Some((800, 600)));
        // A JPEG: start, an APP0 segment of 16 bytes, then a start of frame: height 300, width 400.
        let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xE0, 0, 16];
        jpeg.extend_from_slice(&[0; 14]);
        jpeg.extend_from_slice(&[0xFF, 0xC0, 0, 17, 8, 0x01, 0x2C, 0x01, 0x90]);
        assert_eq!(dimensions(&jpeg, "image/jpeg"), Some((400, 300)));
        let mut webp = b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0\0\0\0\0".to_vec();
        webp.extend_from_slice(&[0x1F, 0x03, 0x00, 0x57, 0x02, 0x00]);
        assert_eq!(dimensions(&webp, "image/webp"), Some((800, 600)));
        assert_eq!(dimensions(b"\x89PNG", "image/png"), None);
    }
}
