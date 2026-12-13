//! `render_document_page` (18.12): a page of a PDF drawn by pdfium. The library is not part of the repository: the drawing
//! tests run when `SESHAT_TEST_PDFIUM` names the folder that holds it (pdfium.dll, libpdfium.so or libpdfium.dylib), and are
//! skipped otherwise; the checks that need no library always run.
#![cfg(feature = "render")]
// Test code: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fmt::Write as _;
use std::path::PathBuf;

use base64::Engine as _;
use serde_json::json;
use seshat_agent_tools::{CancellationToken, ToolContext, ToolOutput, TypedTool};
use seshat_core_types::ToolResultContent;
use seshat_tools_documents::RenderDocumentPage;
use seshat_tools_files::fs::FileStates;
use tempfile::TempDir;

/// A one-page PDF with a black square on it.
fn square_pdf() -> Vec<u8> {
    let stream = "0 g 100 400 300 300 re f";
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R >>".to_owned(),
        format!("<< /Length {} >>\nstream\n{stream}\nendstream", stream.len()),
    ];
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

fn tool(libraries: Vec<PathBuf>) -> RenderDocumentPage {
    RenderDocumentPage::new(FileStates::default(), libraries)
}

async fn run(tool: &RenderDocumentPage, dir: &TempDir, input: serde_json::Value) -> ToolOutput {
    let ctx = ToolContext::new(dir.path(), CancellationToken::new());
    tool.run(serde_json::from_value(input).unwrap(), &ctx).await
}

fn library() -> Option<PathBuf> {
    std::env::var_os("SESHAT_TEST_PDFIUM").map(PathBuf::from)
}

#[tokio::test]
async fn a_missing_library_is_said_and_the_text_tool_is_pointed_to() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.pdf"), square_pdf()).unwrap();
    let nowhere = dir.path().join("no-pdfium-here");
    let out = run(&tool(vec![nowhere]), &dir, json!({"path": "a.pdf"})).await;
    // A pdfium on the machine's own library path would draw the page: only the refusal is checked.
    if out.is_error {
        let text = out.text_content();
        assert!(text.contains("pdfium") && text.contains("read_file"), "{text}");
    }
}

#[tokio::test]
async fn only_pdf_files_and_existing_pages_are_drawn() {
    let Some(folder) = library() else {
        eprintln!("skipped: SESHAT_TEST_PDFIUM is not set");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.pdf"), square_pdf()).unwrap();
    std::fs::write(dir.path().join("note.txt"), "hello").unwrap();
    let tool = tool(vec![folder]);
    let out = run(&tool, &dir, json!({"path": "note.txt"})).await;
    assert!(
        out.is_error && out.text_content().contains("not a PDF"),
        "{}",
        out.text_content()
    );
    let out = run(&tool, &dir, json!({"path": "a.pdf", "page": 2})).await;
    assert!(
        out.is_error && out.text_content().contains("1 pages, not 2"),
        "{}",
        out.text_content()
    );
    let out = run(&tool, &dir, json!({"path": "a.pdf", "page": 0})).await;
    assert!(
        out.is_error && out.text_content().contains("from 1"),
        "{}",
        out.text_content()
    );
    let out = run(&tool, &dir, json!({"path": "../a.pdf"})).await;
    assert!(out.is_error, "outside the working directory");
}

#[tokio::test]
async fn a_page_comes_back_as_a_png_with_the_square_drawn() {
    let Some(folder) = library() else {
        eprintln!("skipped: SESHAT_TEST_PDFIUM is not set");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.pdf"), square_pdf()).unwrap();
    let out = run(&tool(vec![folder]), &dir, json!({"path": "a.pdf", "width": 600})).await;
    assert!(!out.is_error, "{}", out.text_content());
    let text = out.text_content();
    assert!(text.contains("page 1 of 1") && text.contains("image 600x"), "{text}");
    let data = out
        .content
        .iter()
        .find_map(|block| match block {
            ToolResultContent::Image { source } => Some(source.clone()),
            _ => None,
        })
        .expect("an image");
    let seshat_core_types::ImageSource::Base64 { media_type, data } = data else {
        panic!("a base64 image");
    };
    assert_eq!(media_type, "image/png");
    let png = base64::engine::general_purpose::STANDARD.decode(data).unwrap();
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    let decoded = image::load_from_memory(&png).unwrap().into_rgb8();
    let (w, h) = decoded.dimensions();
    // The square sits in the upper middle of the page (PDF y grows upward): its centre is black, a corner is white.
    let centre = decoded.get_pixel(w * 4 / 10, h * 3 / 10);
    let corner = decoded.get_pixel(5, h - 5);
    assert!(centre.0.iter().all(|c| *c < 40), "the square is black: {centre:?}");
    assert!(corner.0.iter().all(|c| *c > 215), "the margin is white: {corner:?}");
}
