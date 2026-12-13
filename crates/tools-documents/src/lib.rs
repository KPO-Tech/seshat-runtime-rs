//! `write_xlsx` and `write_docx`: the tools that make an Excel workbook (cells, live formulas, charts) and a Word document
//! (from Markdown) in the working directory. The model describes the file; the library writes it. Nothing is executed
//! and nothing leaves the working directory.
//!
//! Go reference: none (the Go runtime had no such tools); the Excel and Word readers are in `fs/office.rs`.

mod compute;
mod docx;
mod notebook;
mod present;
#[cfg(feature = "render")]
mod render;
mod xlsx;

pub use docx::{WriteDocx, WriteDocxArgs};
pub use notebook::{NotebookEdit, NotebookEditArgs, NotebookWrite, NotebookWriteArgs};
pub use present::{PresentArtifact, PresentArtifactArgs};
#[cfg(feature = "render")]
pub use render::{RenderDocumentPage, RenderDocumentPageArgs, add_pdfium_folder};
pub use xlsx::{WriteXlsx, WriteXlsxArgs};

use seshat_agent_tools::{ToolOutput, ToolRegistry};
use seshat_tools_files::fs::{FileStates, write_atomic};
use seshat_tools_files::paths::Target;

/// Writes the bytes of a generated file (replacing the file there, if any) and says so.
fn save(target: &Target, bytes: &[u8], states: &FileStates, what: &str) -> ToolOutput {
    let shown = target.shown();
    let refused = states
        .reach(&target.root, &target.path, &shown)
        .and_then(|()| states.check_guard(&target.path, &shown));
    if let Err(refused) = refused {
        return ToolOutput::error(refused);
    }
    if target.path.is_dir() {
        return ToolOutput::error(format!("`{shown}` is a directory"));
    }
    let existed = target.path.exists();
    if let Some(parent) = target.path.parent()
        && let Err(error) = std::fs::create_dir_all(parent)
    {
        return ToolOutput::error(format!("the directories of `{shown}` could not be created: {error}"));
    }
    match write_atomic(&target.path, bytes) {
        Ok(()) => {
            states.saw(&target.path, bytes);
            states.wrote(&target.path, Some(bytes));
            ToolOutput::text(format!(
                "{} `{shown}`: {what} ({} bytes)",
                if existed { "replaced" } else { "created" },
                bytes.len()
            ))
        }
        Err(error) => ToolOutput::error(format!("`{shown}` could not be written: {error}")),
    }
}

/// The 0-based column of letters such as `B` or `AB`.
fn column_index(letters: &str) -> Option<u16> {
    if letters.is_empty() {
        return None;
    }
    let mut column = 0u32;
    for letter in letters.bytes() {
        if !letter.is_ascii_alphabetic() {
            return None;
        }
        column = column * 26 + u32::from(letter.to_ascii_uppercase() - b'A') + 1;
        if column > 16_384 {
            return None;
        }
    }
    u16::try_from(column - 1).ok()
}

/// The letters of a 0-based column.
fn column_name(mut column: u16) -> String {
    let mut name = Vec::new();
    loop {
        name.push(b'A' + u8::try_from(column % 26).unwrap_or(0));
        if column < 26 {
            break;
        }
        column = column / 26 - 1;
    }
    name.reverse();
    String::from_utf8_lossy(&name).into_owned()
}

/// The 0-based row and column of a cell reference such as `B7` or `$B$7`.
fn cell_ref(reference: &str) -> Option<(u32, u16)> {
    let reference = reference.trim().replace('$', "");
    let split = reference.find(|c: char| c.is_ascii_digit())?;
    let (letters, digits) = reference.split_at(split);
    let row: u32 = digits.parse().ok()?;
    if row == 0 || row > 1_048_576 {
        return None;
    }
    Some((row - 1, column_index(letters)?))
}

/// The names of the document tools, for a host that defers them behind `tool_search`: a person rarely asks for a file of
/// these kinds, and a model that sees them offers a Word or Excel file where an answer in the chat was wanted.
///
/// `present_artifact` is not one of them: it shows any file the agent made (a report written as Markdown included), and a model that has
/// to look it up first does not present its deliverable.
pub const DOCUMENT_TOOLS: &[&str] = &[
    "write_xlsx",
    "write_docx",
    "render_document_page",
    "notebook_write",
    "notebook_edit",
];

/// Registers `write_xlsx`, `write_docx`, `present_artifact` and the notebook tools, sharing `states` with the file tools
/// (and `render_document_page` with the feature `render`).
///
/// # Errors
///
/// As [`ToolRegistry::register`]: a tool of the same name is already there.
pub fn register_documents(registry: &mut ToolRegistry, states: &FileStates) -> seshat_core_types::Result<()> {
    registry.register_typed(WriteXlsx::with_states(states.clone()))?;
    registry.register_typed(WriteDocx::with_states(states.clone()))?;
    registry.register_typed(PresentArtifact)?;
    registry.register_typed(NotebookWrite::with_states(states.clone()))?;
    registry.register_typed(NotebookEdit::with_states(states.clone()))?;
    #[cfg(feature = "render")]
    registry.register_typed(RenderDocumentPage::new(states.clone(), Vec::new()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{cell_ref, column_index, column_name};

    #[test]
    fn references_are_read() {
        assert_eq!(column_index("A"), Some(0));
        assert_eq!(column_index("ab"), Some(27));
        assert_eq!(column_index("A1"), None);
        assert_eq!(cell_ref("B7"), Some((6, 1)));
        assert_eq!(cell_ref("$C$2"), Some((1, 2)));
        assert_eq!(cell_ref("7"), None);
        assert_eq!(cell_ref("A0"), None);
        assert_eq!(column_name(0), "A");
        assert_eq!(column_name(27), "AB");
    }
}
