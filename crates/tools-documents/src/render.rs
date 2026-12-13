//! `render_document_page`: one page of a PDF drawn as an image the model can look at (a chart, a table, a scan, a layout that
//! the text layer loses). The drawing is done by pdfium, the PDF library of Chromium, loaded at run time from the folder the
//! app ships it in; when it is not there the tool says what is missing instead of failing without a word.
//!
//! Go reference: `internal/tools/files/documentreader/render_page.go`, which asked an external document service.

// `PDF`, `PNG` and `pdfium` are names, not code.
#![allow(clippy::doc_markdown)]

use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use pdfium_render::prelude::{PdfRenderConfig, Pdfium};
use schemars::JsonSchema;
use serde::Deserialize;
use seshat_core_types::ImageSource;

use seshat_agent_tools::{ToolContext, ToolOutput, TypedTool};
use seshat_tools_files::fs::FileStates;
use seshat_tools_files::paths::{blocking, resolve};

/// The widest image the tool draws, in pixels.
const MAX_WIDTH: u32 = 2400;
/// The width when none is asked, in pixels: legible small print on an A4 page.
const DEFAULT_WIDTH: u32 = 1400;
/// The largest PDF the tool opens.
const MAX_BYTES: u64 = 200 * 1024 * 1024;

/// The folders the program was told hold pdfium (see [`add_pdfium_folder`]).
static FOLDERS: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// Tells the tool of one more folder where pdfium may be, tried after the ones it was made with: the app calls it at start
/// with the folder its installer put the library in (a resource folder that is not beside the program on every system).
pub fn add_pdfium_folder(folder: PathBuf) {
    let mut folders = FOLDERS.lock().unwrap_or_else(PoisonError::into_inner);
    if !folders.contains(&folder) {
        folders.push(folder);
    }
}

/// Arguments of `render_document_page`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RenderDocumentPageArgs {
    /// The PDF file, in the working directory.
    pub path: String,
    /// The page to draw, counted from 1.
    pub page: Option<u32>,
    /// The width of the image in pixels (up to 2400; 1400 when left out). Ask for more to read small print.
    pub width: Option<u32>,
}

/// Draws a page of a PDF as an image.
#[derive(Clone, Debug, Default)]
pub struct RenderDocumentPage {
    states: FileStates,
    /// The folders where the pdfium library may be, tried in order before the system's.
    libraries: Vec<PathBuf>,
}

impl RenderDocumentPage {
    /// The tool, sharing `states` with the file tools, looking for pdfium in `libraries` first, then in the folder named by
    /// the folders given to [`add_pdfium_folder`], then in `SESHAT_PDFIUM_DIR`, then beside the program, then in the system.
    #[must_use]
    pub fn new(states: FileStates, libraries: Vec<PathBuf>) -> Self {
        Self { states, libraries }
    }

    fn folders(&self) -> Vec<PathBuf> {
        let mut folders = self.libraries.clone();
        folders.extend(FOLDERS.lock().unwrap_or_else(PoisonError::into_inner).iter().cloned());
        if let Some(dir) = std::env::var_os("SESHAT_PDFIUM_DIR") {
            folders.push(PathBuf::from(dir));
        }
        if let Some(dir) = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(Path::to_path_buf))
        {
            folders.push(dir.join("pdfium"));
            folders.push(dir);
        }
        folders
    }

    fn pdfium(&self) -> Result<Pdfium, String> {
        let mut tried = Vec::new();
        for folder in self.folders() {
            let library = Pdfium::pdfium_platform_library_name_at_path(&folder);
            match Pdfium::bind_to_library(&library) {
                Ok(bindings) => return Ok(Pdfium::new(bindings)),
                Err(_) => tried.push(folder.display().to_string()),
            }
        }
        match Pdfium::bind_to_system_library() {
            Ok(bindings) => Ok(Pdfium::new(bindings)),
            Err(_) => Err(format!(
                "the PDF renderer (pdfium) is not installed: its library ({}) was not found in {} nor on the system. Without it, \
                 read_file still gives the text of the PDF, and the image of a scanned page.",
                Pdfium::pdfium_platform_library_name().to_string_lossy(),
                if tried.is_empty() {
                    "any folder".to_owned()
                } else {
                    tried.join(", ")
                }
            )),
        }
    }
}

impl TypedTool for RenderDocumentPage {
    type Args = RenderDocumentPageArgs;

    fn name(&self) -> &'static str {
        "render_document_page"
    }

    fn description(&self) -> &'static str {
        "Draw one page of a PDF as an image and look at it: a chart, a table, a scan, a form, a layout that the text of \
         read_file loses. The image comes back in the result. Give the `page` (from 1) and, to read small print, a larger \
         `width` (up to 2400 pixels). For the words of a page, read_file is cheaper: use this one when the picture matters."
    }

    fn read_only(&self) -> bool {
        true
    }

    async fn run(&self, args: RenderDocumentPageArgs, ctx: &ToolContext) -> ToolOutput {
        let page = args.page.unwrap_or(1);
        if page == 0 {
            return ToolOutput::error("pages are counted from 1");
        }
        let width = args.width.unwrap_or(DEFAULT_WIDTH).clamp(200, MAX_WIDTH);
        let root = ctx.working_dir.clone();
        let this = self.clone();
        blocking(move || {
            let target = match resolve(&root, &args.path) {
                Ok(target) => target,
                Err(message) => return ToolOutput::error(message),
            };
            let shown = target.shown();
            if let Err(refused) = this.states.reach(&target.root, &target.path, &shown) {
                return ToolOutput::error(refused);
            }
            match std::fs::metadata(&target.path) {
                Ok(meta) if meta.len() > MAX_BYTES => {
                    return ToolOutput::error(format!("`{shown}` is larger than the {MAX_BYTES} bytes the tool opens"));
                }
                Ok(meta) if meta.is_dir() => return ToolOutput::error(format!("`{shown}` is a directory")),
                Ok(_) => {}
                Err(error) => return ToolOutput::error(format!("`{shown}` cannot be read: {error}")),
            }
            if !shown.to_ascii_lowercase().ends_with(".pdf") {
                return ToolOutput::error(format!(
                    "`{shown}` is not a PDF: only PDF pages are drawn (read_file reads Word, Excel and PowerPoint files as text)"
                ));
            }
            match this.draw(&target.path, page, width) {
                Ok((png, pages, w, h)) => ToolOutput::text(format!(
                    "`{shown}`, page {page} of {pages}: image {w}x{h}, {} bytes",
                    png.len()
                ))
                .with_image(ImageSource::Base64 {
                    media_type: "image/png".to_owned(),
                    data: STANDARD.encode(&png),
                }),
                Err(message) => ToolOutput::error(message),
            }
        })
        .await
    }
}

impl RenderDocumentPage {
    /// The PNG of a page, the number of pages and the size drawn.
    fn draw(&self, path: &Path, page: u32, width: u32) -> Result<(Vec<u8>, usize, u32, u32), String> {
        let pdfium = self.pdfium()?;
        let document = pdfium
            .load_pdf_from_file(path, None)
            .map_err(|error| format!("the PDF could not be opened: {error}"))?;
        let pages = document.pages();
        let count = usize::try_from(pages.len()).unwrap_or(0);
        let index = i32::try_from(page - 1).map_err(|_| format!("the document has {count} pages"))?;
        if usize::try_from(index).unwrap_or(usize::MAX) >= count {
            return Err(format!("the document has {count} pages, not {page}"));
        }
        let drawn = pages
            .get(index)
            .map_err(|error| format!("page {page} could not be read: {error}"))?;
        let image = drawn
            .render_with_config(&PdfRenderConfig::new().set_target_width(i32::try_from(width).unwrap_or(1400)))
            .map_err(|error| format!("page {page} could not be drawn: {error}"))?
            .as_image()
            .map_err(|error| format!("page {page} could not be turned into an image: {error}"))?
            .into_rgb8();
        let (w, h) = image.dimensions();
        let mut png = std::io::Cursor::new(Vec::new());
        image
            .write_to(&mut png, image::ImageFormat::Png)
            .map_err(|error| format!("the image could not be encoded: {error}"))?;
        Ok((png.into_inner(), count, w, h))
    }
}
