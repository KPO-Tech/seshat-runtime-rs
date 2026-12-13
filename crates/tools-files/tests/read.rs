//! `read_file` on each kind of file, through the registry, every fixture made by the test.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fmt::Write as _;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};
use seshat_agent_tools::{CancellationToken, ToolContext, ToolOutput, ToolRegistry};
use seshat_core_types::{ImageSource, ToolResultContent};
use seshat_tools_files::fs::ReadFile;
use tempfile::TempDir;

struct Workspace {
    dir: TempDir,
    registry: ToolRegistry,
}

impl Workspace {
    fn with(tool: ReadFile) -> Self {
        let mut registry = ToolRegistry::new();
        registry.register_typed(tool).unwrap();
        Self {
            dir: tempfile::tempdir().unwrap(),
            registry,
        }
    }

    fn new() -> Self {
        Self::with(ReadFile::default())
    }

    fn file(&self, name: &str, content: impl AsRef<[u8]>) {
        std::fs::write(self.dir.path().join(name), content).unwrap();
    }

    async fn read(&self, input: Value) -> ToolOutput {
        let ctx = ToolContext::new(self.dir.path(), CancellationToken::new());
        self.registry.call("read_file", input, &ctx).await
    }

    async fn ok(&self, path: &str) -> String {
        let output = self.read(json!({"path": path})).await;
        assert!(!output.is_error, "{}", output.text_content());
        output.text_content()
    }

    async fn error(&self, path: &str) -> String {
        let output = self.read(json!({"path": path})).await;
        assert!(output.is_error, "should fail: {}", output.text_content());
        output.text_content()
    }
}

#[tokio::test]
async fn text_in_other_encodings_is_read_and_says_so() {
    let ws = Workspace::new();
    let mut utf16 = vec![0xFF, 0xFE];
    utf16.extend("héllo\r\nworld".encode_utf16().flat_map(u16::to_le_bytes));
    ws.file("utf16.txt", utf16);
    ws.file("latin.txt", b"caf\xE9 \x80 10\n");
    ws.file("bom.txt", b"\xEF\xBB\xBFplain\n");
    assert_eq!(
        ws.ok("utf16.txt").await,
        "[read as UTF-16 LE]\n     1\théllo\n     2\tworld"
    );
    assert_eq!(
        ws.ok("latin.txt").await,
        "[read as Windows-1252 (it is not UTF-8)]\n     1\tcafé € 10"
    );
    assert_eq!(ws.ok("bom.txt").await, "     1\tplain");
}

fn png(width: u32, height: u32) -> Vec<u8> {
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    png.extend_from_slice(&width.to_be_bytes());
    png.extend_from_slice(&height.to_be_bytes());
    png.extend_from_slice(&[8, 6, 0, 0, 0]);
    png
}

#[tokio::test]
async fn an_image_is_sent_as_an_image() {
    let ws = Workspace::new();
    let bytes = png(640, 480);
    ws.file("shot.png", &bytes);
    // The name does not count: a PNG named `.dat` is still an image.
    ws.file("shot.dat", &bytes);
    for name in ["shot.png", "shot.dat"] {
        let output = ws.read(json!({"path": name})).await;
        assert!(!output.is_error);
        assert_eq!(
            output.content[0],
            ToolResultContent::Text {
                text: format!("`{name}`: PNG image, 640x480, {} bytes", bytes.len())
            }
        );
        let ToolResultContent::Image {
            source: ImageSource::Base64 { media_type, data },
        } = &output.content[1]
        else {
            panic!("an image block: {:?}", output.content);
        };
        assert_eq!(media_type, "image/png");
        assert_eq!(STANDARD.decode(data).unwrap(), bytes);
    }

    let mut small = ReadFile::default();
    small.max_image_bytes = 10;
    let ws = Workspace::with(small);
    ws.file("big.png", png(1, 1));
    assert_eq!(
        ws.error("big.png").await,
        "`big.png`: PNG image, 1x1, 29 bytes: more than the 10 bytes read_file sends"
    );
}

#[tokio::test]
async fn a_notebook_comes_as_cells_and_outputs() {
    let ws = Workspace::new();
    let notebook = json!({
        "nbformat": 4,
        "cells": [
            {"cell_type": "markdown", "source": ["# Title\n", "Some *text*."]},
            {"cell_type": "code", "source": "print('hi')\n1 + 1", "outputs": [
                {"output_type": "stream", "name": "stdout", "text": ["hi\n"]},
                {"output_type": "execute_result", "data": {"text/plain": "2", "image/png": "iVBOR..."}}
            ]},
            {"cell_type": "code", "source": "1 / 0", "outputs": [
                {"output_type": "error", "ename": "ZeroDivisionError", "evalue": "division by zero", "traceback": []}
            ]}
        ]
    });
    ws.file("work.ipynb", serde_json::to_vec_pretty(&notebook).unwrap());
    let text = ws.ok("work.ipynb").await;
    let lines: Vec<&str> = text
        .lines()
        .map(|line| line.split_once('\t').map_or(line, |(_, rest)| rest))
        .collect();
    assert_eq!(
        lines,
        [
            "[notebook, 3 cells]",
            "[cell 1, markdown]",
            "# Title",
            "Some *text*.",
            "[cell 2, code]",
            "print('hi')",
            "1 + 1",
            "[output]",
            "hi",
            "[output]",
            "2",
            "[output not shown: image/png]",
            "[cell 3, code]",
            "1 / 0",
            "[error] ZeroDivisionError: division by zero",
        ]
    );
    let part = ws.read(json!({"path": "work.ipynb", "offset": 5, "limit": 2})).await;
    assert!(
        part.text_content().contains("     5\tprint('hi')"),
        "{}",
        part.text_content()
    );

    // Not JSON after all: read as text.
    ws.file("broken.ipynb", "{ not json");
    assert_eq!(ws.ok("broken.ipynb").await, "     1\t{ not json");
}

#[tokio::test]
async fn binary_files_are_named_not_read() {
    let ws = Workspace::new();
    ws.file("report.docx", b"PK\x03\x04\x14\0\0\0word/document.xml");
    ws.file("app.db", b"SQLite format 3\0\x10\0");
    ws.file("noise.bin", [1_u8, 2, 0, 3]);
    assert_eq!(
        ws.error("report.docx").await,
        "`report.docx` is a Word document (DOCX) (25 bytes); read_file reads text, images, PDF, Word, Excel, PowerPoint and notebooks"
    );
    assert!(
        ws.error("app.db")
            .await
            .starts_with("`app.db` is an SQLite database (18 bytes)")
    );
    assert!(
        ws.error("noise.bin")
            .await
            .starts_with("`noise.bin` is a binary file (4 bytes)")
    );
}

/// A PDF with one page per text, in Helvetica; an empty text gives a page with nothing on it.
fn pdf(pages: &[&str]) -> Vec<u8> {
    let streams: Vec<String> = pages
        .iter()
        .map(|text| {
            if text.is_empty() {
                String::new()
            } else {
                format!("BT /F1 24 Tf 72 720 Td ({text}) Tj ET")
            }
        })
        .collect();
    pdf_of(&streams)
}

/// A PDF with one page per content stream; the pages may use the font `/F1` (Helvetica) and the image `/Im1` (one
/// grey pixel, to be stretched over a page).
fn pdf_of(streams: &[String]) -> Vec<u8> {
    let count = streams.len();
    let kids: Vec<String> = (0..count).map(|i| format!("{} 0 R", 5 + 2 * i)).collect();
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        format!("<< /Type /Pages /Kids [{}] /Count {count} >>", kids.join(" ")),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_owned(),
        "<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8 /Length 1 >>\nstream\n\u{7f}\nendstream"
            .to_owned(),
    ];
    for (i, stream) in streams.iter().enumerate() {
        objects.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 3 0 R >> /XObject << /Im1 4 0 R >> >> /Contents {} 0 R >>",
            6 + 2 * i
        ));
        objects.push(format!("<< /Length {} >>\nstream\n{stream}\nendstream", stream.len()));
    }
    let mut out = String::from("%PDF-1.4\n");
    let mut offsets = Vec::new();
    for (i, object) in objects.iter().enumerate() {
        offsets.push(out.len());
        let _ = write!(out, "{} 0 obj\n{object}\nendobj\n", i + 1);
    }
    let xref = out.len();
    let _ = write!(out, "xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
    for offset in offsets {
        let _ = writeln!(out, "{offset:010} 00000 n ");
    }
    let _ = write!(
        out,
        "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
        objects.len() + 1
    );
    out.into_bytes()
}

#[cfg(feature = "pdf")]
#[tokio::test]
async fn a_pdf_comes_as_its_text_page_by_page() {
    let ws = Workspace::new();
    ws.file("doc.pdf", pdf(&["Hello PDF", "Page two"]));
    let text = ws.ok("doc.pdf").await;
    assert!(text.starts_with("[PDF, 2 pages]\n     1\t[page 1]"), "{text}");
    let (first, second) = text.split_once("[page 2]").unwrap();
    assert!(first.contains("Hello PDF") && second.contains("Page two"), "{text}");
    let page_two = ws.read(json!({"path": "doc.pdf", "offset": 3})).await.text_content();
    assert!(
        !page_two.contains("Hello PDF") && page_two.contains("Page two"),
        "{page_two}"
    );

    ws.file("scan.pdf", pdf(&["", ""]));
    assert_eq!(
        ws.error("scan.pdf").await,
        "`scan.pdf` is a PDF of 2 pages with no text in it (a scan?): read_file does not read the text of images"
    );
    ws.file("broken.pdf", "%PDF-1.4\nnot a pdf at all");
    assert!(
        ws.error("broken.pdf")
            .await
            .starts_with("`broken.pdf` could not be read as a PDF: ")
    );
}

#[cfg(feature = "pdf")]
/// A ruled table of three rows and two columns.
fn table_page() -> String {
    let mut stream =
        String::from("0.5 w 72 640 300 90 re S 222 640 m 222 730 l S 72 700 m 372 700 l S 72 670 m 372 670 l S\n");
    let cells = [
        (76, 712, "Fruit"),
        (226, 712, "Amount"),
        (76, 682, "Apples"),
        (226, 682, "12"),
        (76, 652, "Pears"),
        (226, 652, "7"),
    ];
    for (x, y, text) in cells {
        let _ = writeln!(stream, "BT /F1 11 Tf {x} {y} Td ({text}) Tj ET");
    }
    stream
}

#[cfg(feature = "pdf")]
/// A scanned page: an image over the whole page, and the text an OCR wrote under it, invisible.
fn scanned_page(layer: &str) -> String {
    let mut stream = String::from("q 612 0 0 792 0 0 cm /Im1 Do Q\n");
    if !layer.is_empty() {
        let _ = write!(stream, "BT 3 Tr /F1 12 Tf 72 720 Td ({layer}) Tj ET");
    }
    stream
}

#[cfg(feature = "pdf")]
#[tokio::test]
async fn a_pdf_table_comes_as_a_markdown_table() {
    let ws = Workspace::new();
    ws.file("table.pdf", pdf_of(&[table_page()]));
    let text = ws.ok("table.pdf").await;
    let rows: Vec<String> = text
        .lines()
        .filter_map(|line| line.split_once('\t').map(|(_, rest)| rest.replace(' ', "")))
        .filter(|line| line.starts_with('|'))
        .collect();
    assert!(rows.len() >= 3, "a Markdown table: {text}");
    assert!(rows.iter().any(|row| row.contains("|Fruit|Amount|")), "{text}");
    assert!(rows.iter().any(|row| row.contains("|Apples|12|")), "{text}");
    assert!(rows.iter().any(|row| row.contains("|Pears|7|")), "{text}");
}

#[cfg(feature = "pdf")]
#[tokio::test]
async fn a_scanned_page_gives_its_text_layer_and_is_named() {
    let ws = Workspace::new();
    let typed = "BT /F1 12 Tf 72 720 Td (A typed page with enough words to read as text.) Tj ET".to_owned();
    ws.file(
        "mixed.pdf",
        pdf_of(&[typed, scanned_page("Invoice 4711 total 99.50"), scanned_page("")]),
    );
    let text = ws.ok("mixed.pdf").await;
    assert!(
        text.starts_with("[PDF, 3 pages, 2 scanned (their text is the layer under the image, if any)]"),
        "{text}"
    );
    assert!(text.contains("[page 1]") && text.contains("A typed page"), "{text}");
    let (_, scanned) = text
        .split_once("[page 2, scanned: its text layer]")
        .expect("page 2 named");
    assert!(scanned.contains("Invoice 4711 total 99.50"), "{text}");
    assert!(text.contains("[page 3, scanned, no text]"), "{text}");
}

#[cfg(not(feature = "pdf"))]
#[tokio::test]
async fn without_the_feature_a_pdf_is_named() {
    let ws = Workspace::new();
    let bytes = pdf(&["Hello PDF"]);
    ws.file("doc.pdf", &bytes);
    assert_eq!(
        ws.error("doc.pdf").await,
        format!(
            "`doc.pdf` is a PDF ({} bytes); this build of read_file does not read PDF (feature `pdf`)",
            bytes.len()
        )
    );
}

#[tokio::test]
async fn an_unchanged_file_read_again_is_answered_shortly() {
    let ws = Workspace::new();
    ws.file("a.txt", "one\ntwo\n");
    let full = "     1\tone\n     2\ttwo";
    assert_eq!(ws.ok("a.txt").await, full);
    let short = ws.ok("a.txt").await;
    assert!(
        short.starts_with("`a.txt` has not changed since you read it"),
        "{short}"
    );
    assert_eq!(ws.ok("a.txt").await, full, "asked again, the content comes back");

    // Another range, or a changed file, is read in full.
    let part = ws.read(json!({"path": "a.txt", "offset": 2})).await.text_content();
    assert!(part.starts_with("     2\ttwo"), "{part}");
    ws.file("a.txt", "one\nTWO\n");
    assert_eq!(ws.ok("a.txt").await, "     1\tone\n     2\tTWO");
    // The same length and the same time can still be another content.
    ws.file("a.txt", "one\nTwo\n");
    assert_eq!(ws.ok("a.txt").await, "     1\tone\n     2\tTwo");

    // A read that failed is not remembered.
    for _ in 0..2 {
        let failed = ws.read(json!({"path": "a.txt", "offset": 9})).await;
        assert!(failed.is_error && failed.text_content().contains("past its end"));
    }
}

#[tokio::test]
async fn a_word_document_is_read_as_markdown() {
    use std::io::Write as _;
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    writer
        .start_file("word/document.xml", zip::write::SimpleFileOptions::default())
        .unwrap();
    writer
        .write_all(
            b"<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:body>\
              <w:p><w:r><w:t>Study of the market</w:t></w:r></w:p></w:body></w:document>",
        )
        .unwrap();
    let bytes = writer.finish().unwrap().into_inner();
    let ws = Workspace::new();
    ws.file("report.docx", bytes);
    let text = ws.ok("report.docx").await;
    assert!(text.starts_with("[Word document, 1 paragraphs, 0 tables]"), "{text}");
    assert!(text.contains("Study of the market"), "{text}");
}

/// A deck of `slides` slides, each holding `size` characters of text.
fn deck(slides: usize, size: usize) -> Vec<u8> {
    use std::io::Write as _;
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    let mut ids = String::new();
    let mut rels = String::new();
    for number in 1..=slides {
        let _ = write!(ids, "<p:sldId id=\"{}\" r:id=\"rId{number}\"/>", 255 + number);
        let _ = write!(
            rels,
            "<Relationship Id=\"rId{number}\" Type=\"x\" Target=\"slides/slide{number}.xml\"/>"
        );
        writer
            .start_file(format!("ppt/slides/slide{number}.xml"), options)
            .unwrap();
        let text = format!("slide{number} {}", "x".repeat(size));
        writer
            .write_all(
                format!(
                    "<p:sld xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" \
                     xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><p:cSld><p:spTree>\
                     <p:sp><p:txBody><a:p><a:r><a:t>{text}</a:t></a:r></a:p></p:txBody></p:sp>\
                     </p:spTree></p:cSld></p:sld>"
                )
                .as_bytes(),
            )
            .unwrap();
    }
    writer.start_file("ppt/presentation.xml", options).unwrap();
    writer
        .write_all(
            format!(
                "<p:presentation xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" \
                 xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">\
                 <p:sldIdLst>{ids}</p:sldIdLst></p:presentation>"
            )
            .as_bytes(),
        )
        .unwrap();
    writer.start_file("ppt/_rels/presentation.xml.rels", options).unwrap();
    writer
        .write_all(
            format!("<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">{rels}</Relationships>")
                .as_bytes(),
        )
        .unwrap();
    writer.finish().unwrap().into_inner()
}

#[tokio::test]
async fn a_long_deck_is_read_by_pages_and_says_where_to_go_on() {
    let ws = Workspace::new();
    ws.file("deck.pptx", deck(3, 50_000));
    let first = ws.ok("deck.pptx").await;
    assert!(
        first.starts_with("[PowerPoint presentation, 3 slides; pages 1-2 of 3]"),
        "{}",
        &first[..120]
    );
    assert!(first.contains("slide2") && !first.contains("slide3"));
    assert!(first.ends_with("[read on with pages \"3-\"]"));
    let last = ws.read(json!({"path": "deck.pptx", "pages": "3-"})).await;
    let text = last.text_content();
    assert!(
        !last.is_error && text.contains("pages 3-3 of 3") && text.contains("slide3"),
        "{}",
        &text[..120]
    );
    assert!(!text.contains("read on with pages"));
}

#[tokio::test]
async fn pages_pick_slides_and_are_checked() {
    let ws = Workspace::new();
    ws.file("deck.pptx", deck(3, 10));
    let second = ws.read(json!({"path": "deck.pptx", "pages": "2"})).await;
    assert!(!second.is_error, "{}", second.text_content());
    assert!(second.text_content().contains("slide2") && !second.text_content().contains("slide1"));
    let past = ws.read(json!({"path": "deck.pptx", "pages": "9"})).await;
    assert!(
        past.is_error && past.text_content().contains("has 3 pages"),
        "{}",
        past.text_content()
    );
    let wrong = ws.read(json!({"path": "deck.pptx", "pages": "two"})).await;
    assert!(
        wrong.is_error && wrong.text_content().contains("not a page"),
        "{}",
        wrong.text_content()
    );
    ws.file("notes.txt", "a text");
    let text = ws.read(json!({"path": "notes.txt", "pages": "1"})).await;
    // A text file has no pages: the argument is ignored, as `offset` is for an image.
    assert!(!text.is_error, "{}", text.text_content());
}
