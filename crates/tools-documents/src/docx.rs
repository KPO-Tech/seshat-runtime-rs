//! `write_docx`: a Word document from the Markdown the model writes: headings, paragraphs, bold and italic, bullet and
//! numbered lists (nested), tables, quotes, code blocks, page breaks.

use docx_rs::{
    AbstractNumbering, BreakType, Docx, IndentLevel, Level, LevelJc, LevelText, NumberFormat, Numbering, NumberingId,
    Paragraph, Run, RunFonts, Shading, ShdType, SpecialIndentType, Start, Style, StyleType, Table, TableBorders,
    TableCell, TableRow,
};
use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use schemars::JsonSchema;
use serde::Deserialize;

use super::save;
use seshat_agent_tools::{ToolContext, ToolOutput, TypedTool};
use seshat_tools_files::fs::FileStates;
use seshat_tools_files::paths::{blocking, resolve};

/// The most Markdown one call turns into a document.
const MAX_MARKDOWN_BYTES: usize = 4 * 1024 * 1024;

/// A line that makes a page break.
const PAGE_BREAK: &str = "\\newpage";

/// Arguments of `write_docx`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WriteDocxArgs {
    /// Path of the `.docx` file, relative to the working directory. Missing directories are created; a file there is
    /// replaced.
    pub path: String,
    /// The document, in Markdown: `#` to `######` headings, paragraphs, `**bold**`, `*italic*`, `` `code` ``, `-` and
    /// `1.` lists (nested by indenting), pipe tables (`| a | b |` with the `|---|---|` line), `>` quotes, fenced code
    /// blocks. A line holding only `\newpage` makes a page break.
    #[serde(default)]
    pub markdown: Option<String>,
    /// Instead of `markdown`: a Markdown file of the working directory, written in parts. Give one of the two.
    #[serde(default)]
    pub markdown_path: Option<String>,
    /// A title shown first, in the title style.
    pub title: Option<String>,
}

/// Writes a Word document from Markdown.
#[derive(Clone, Debug, Default)]
pub struct WriteDocx {
    states: FileStates,
}

impl WriteDocx {
    /// The tool, sharing `states` with the other file tools.
    #[must_use]
    pub fn with_states(states: FileStates) -> Self {
        Self { states }
    }
}

impl TypedTool for WriteDocx {
    type Args = WriteDocxArgs;

    fn name(&self) -> &'static str {
        "write_docx"
    }

    fn description(&self) -> &'static str {
        "Create a Word document (.docx) from Markdown, only when the person asks for a Word file (an answer, a table or a chart is written in the chat instead). Headings, paragraphs, bold, italic, lists, tables, quotes, code, page breaks (a line `\newpage`). For a long report write the Markdown in parts (write_file, then write_file with `append`) and give `markdown_path`. A file at the path is replaced. For editable tables of numbers use write_xlsx."
    }

    async fn run(&self, args: WriteDocxArgs, ctx: &ToolContext) -> ToolOutput {
        let root = ctx.working_dir.clone();
        let states = self.states.clone();
        let path = args.path.clone();
        let written = blocking(move || match resolve(&root, &args.path) {
            Ok(target) => {
                match markdown_of(&root, &args, &states).and_then(|markdown| build(&markdown, args.title.as_deref())) {
                    Ok((bytes, summary)) => save(&target, &bytes, &states, &summary),
                    Err(message) => ToolOutput::error(message),
                }
            }
            Err(message) => ToolOutput::error(message),
        })
        .await;
        self.states
            .after_write(ctx.working_dir.clone(), vec![path], written)
            .await
    }
}

/// The Markdown to write: given in the call, or read from the file `markdown_path` names.
fn markdown_of(root: &std::path::Path, args: &WriteDocxArgs, states: &FileStates) -> Result<String, String> {
    match (&args.markdown, &args.markdown_path) {
        (Some(_), Some(_)) => Err("give `markdown` or `markdown_path`, not both".to_owned()),
        (Some(text), None) => Ok(text.clone()),
        (None, Some(path)) => {
            let source = resolve(root, path)?;
            let shown = source.shown();
            states.reach(&source.root, &source.path, &shown)?;
            std::fs::read_to_string(&source.path)
                .map_err(|error| format!("`{shown}` could not be read as text: {error}"))
        }
        (None, None) => {
            Err("give the document's `markdown`, or the `markdown_path` of a file that holds it".to_owned())
        }
    }
}

/// The bytes of the document and a line about it.
fn build(markdown: &str, title: Option<&str>) -> Result<(Vec<u8>, String), String> {
    if markdown.trim().is_empty() && title.is_none() {
        return Err("`markdown` is empty: there is nothing to write".to_owned());
    }
    if markdown.len() > MAX_MARKDOWN_BYTES {
        return Err(format!(
            "`markdown` is {} bytes: at most {MAX_MARKDOWN_BYTES}",
            markdown.len()
        ));
    }
    let mut builder = Builder::new();
    if let Some(title) = title {
        builder.push(Paragraph::new().style("Title").add_run(Run::new().add_text(title)));
        builder.paragraphs += 1;
    }
    let options = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH;
    for event in Parser::new_ext(markdown, options) {
        builder.event(event);
    }
    builder.finish_paragraph();
    let (docx, paragraphs, tables) = builder.into_parts();
    let mut bytes = Vec::new();
    docx.build()
        .pack(std::io::Cursor::new(&mut bytes))
        .map_err(|error| format!("the document could not be built: {error}"))?;
    Ok((
        bytes,
        format!("Word document, {paragraphs} paragraphs, {tables} tables"),
    ))
}

/// What a paragraph being collected will be.
#[derive(Default)]
struct Pending {
    style: Option<String>,
    numbering: Option<(usize, usize)>,
    indent: bool,
    runs: Vec<Run>,
    /// The text of the paragraph, without its formatting.
    plain: String,
}

/// One list being read.
struct ListState {
    numbering: usize,
}

struct Builder {
    docx: Docx,
    pending: Pending,
    lists: Vec<ListState>,
    next_numbering: usize,
    bold: usize,
    italic: usize,
    code: usize,
    quote: usize,
    in_code_block: bool,
    in_image: bool,
    table: Option<TableState>,
    paragraphs: usize,
    tables: usize,
}

#[derive(Default)]
struct TableState {
    rows: Vec<Vec<Vec<Run>>>,
    row: Vec<Vec<Run>>,
    head: bool,
}

fn heading_style(level: HeadingLevel) -> String {
    let number = match level {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    };
    format!("Heading{number}")
}

impl Builder {
    fn new() -> Self {
        let mut docx = Docx::new()
            .page_size(11_906, 16_838)
            .default_fonts(RunFonts::new().ascii("Calibri").hi_ansi("Calibri").east_asia("Calibri"))
            .default_size(22);
        docx = docx.add_style(
            Style::new("Title", StyleType::Paragraph)
                .name("Title")
                .size(52)
                .bold()
                .color("1F3864"),
        );
        // Half-points: 16, 14, 13, 12, 11, 11 points.
        for (number, size) in [(1, 32), (2, 28), (3, 26), (4, 24), (5, 22), (6, 22)] {
            docx = docx.add_style(
                Style::new(format!("Heading{number}"), StyleType::Paragraph)
                    .name(format!("heading {number}"))
                    .size(size)
                    .bold()
                    .color("2F5496"),
            );
        }
        Self {
            docx,
            pending: Pending::default(),
            lists: Vec::new(),
            next_numbering: 1,
            bold: 0,
            italic: 0,
            code: 0,
            quote: 0,
            in_code_block: false,
            in_image: false,
            table: None,
            paragraphs: 0,
            tables: 0,
        }
    }

    fn into_parts(self) -> (Docx, usize, usize) {
        (self.docx, self.paragraphs, self.tables)
    }

    fn push(&mut self, paragraph: Paragraph) {
        let docx = std::mem::take(&mut self.docx);
        self.docx = docx.add_paragraph(paragraph);
    }

    fn run(&self, text: &str) -> Run {
        let mut run = Run::new().add_text(text);
        if self.bold > 0 {
            run = run.bold();
        }
        if self.italic > 0 || self.quote > 0 {
            run = run.italic();
        }
        if self.code > 0 {
            run = run
                .fonts(RunFonts::new().ascii("Consolas").hi_ansi("Consolas"))
                .size(20);
        }
        run
    }

    fn add_run(&mut self, run: Run) {
        match self.table.as_mut().and_then(|table| table.row.last_mut()) {
            Some(cell) => cell.push(run),
            None => self.pending.runs.push(run),
        }
    }

    /// Starts a list's numbering (an abstract numbering of its own, so a numbered list starts again at 1).
    fn new_list(&mut self, ordered: bool) {
        let id = self.next_numbering;
        self.next_numbering += 1;
        let mut abstract_numbering = AbstractNumbering::new(id);
        for level in 0..4usize {
            let (format, text) = if ordered {
                match level % 3 {
                    0 => ("decimal", format!("%{}.", level + 1)),
                    1 => ("lowerLetter", format!("%{}.", level + 1)),
                    _ => ("lowerRoman", format!("%{}.", level + 1)),
                }
            } else {
                (
                    "bullet",
                    match level % 3 {
                        0 => "\u{2022}".to_owned(),
                        1 => "\u{25E6}".to_owned(),
                        _ => "\u{25AA}".to_owned(),
                    },
                )
            };
            let left = i32::try_from(720 * (level + 1)).unwrap_or(720);
            abstract_numbering = abstract_numbering.add_level(
                Level::new(
                    level,
                    Start::new(1),
                    NumberFormat::new(format),
                    LevelText::new(text),
                    LevelJc::new("left"),
                )
                .indent(Some(left), Some(SpecialIndentType::Hanging(360)), None, None),
            );
        }
        let docx = std::mem::take(&mut self.docx);
        self.docx = docx
            .add_abstract_numbering(abstract_numbering)
            .add_numbering(Numbering::new(id, id));
        self.lists.push(ListState { numbering: id });
    }

    /// Ends the paragraph being collected, if it holds anything.
    fn finish_paragraph(&mut self) {
        let pending = std::mem::take(&mut self.pending);
        if pending.runs.is_empty() {
            return;
        }
        let mut paragraph = Paragraph::new();
        if pending.plain.trim() == PAGE_BREAK {
            paragraph = paragraph.add_run(Run::new().add_break(BreakType::Page));
        } else {
            for run in pending.runs {
                paragraph = paragraph.add_run(run);
            }
        }
        if let Some(style) = &pending.style {
            paragraph = paragraph.style(style);
        }
        if let Some((id, level)) = pending.numbering {
            paragraph = paragraph.numbering(NumberingId::new(id), IndentLevel::new(level));
        }
        if pending.indent {
            paragraph = paragraph.indent(Some(720), None, None, None);
        }
        self.paragraphs += 1;
        self.push(paragraph);
    }

    fn begin(&mut self, style: Option<String>) {
        self.finish_paragraph();
        self.pending.style = style;
        if self.quote > 0 {
            self.pending.indent = true;
        }
    }

    fn event(&mut self, event: Event) {
        match event {
            Event::Start(tag) => self.start(&tag),
            Event::End(tag) => self.end(tag),
            Event::Text(text) | Event::Code(text) if self.in_image => {
                let _ = text;
            }
            Event::Text(text) => {
                if self.in_code_block {
                    for line in text.trim_end_matches('\n').split('\n') {
                        self.finish_paragraph();
                        self.code += 1;
                        let run = self.run(line);
                        self.code -= 1;
                        self.pending.runs.push(run);
                        self.pending.indent = true;
                    }
                } else {
                    if self.table.is_none() {
                        self.pending.plain.push_str(&text);
                    }
                    let run = self.run(&text);
                    self.add_run(run);
                }
            }
            Event::Code(text) => {
                self.code += 1;
                let run = self.run(&text);
                self.code -= 1;
                self.add_run(run);
            }
            Event::SoftBreak => {
                let run = self.run(" ");
                self.add_run(run);
            }
            Event::HardBreak => self.add_run(Run::new().add_break(BreakType::TextWrapping)),
            _ => {}
        }
    }

    fn start(&mut self, tag: &Tag) {
        match tag {
            Tag::Heading { level, .. } => self.begin(Some(heading_style(*level))),
            Tag::Paragraph => {
                // A paragraph inside a list item continues the item.
                if self.lists.is_empty() && self.table.is_none() {
                    self.begin(None);
                }
            }
            Tag::BlockQuote(_) => self.quote += 1,
            Tag::CodeBlock(_) => {
                self.finish_paragraph();
                self.in_code_block = true;
            }
            Tag::List(first) => {
                self.finish_paragraph();
                self.new_list(first.is_some());
            }
            Tag::Item => {
                self.finish_paragraph();
                if let Some(list) = self.lists.last() {
                    self.pending.numbering = Some((list.numbering, self.lists.len() - 1));
                }
            }
            Tag::Emphasis => self.italic += 1,
            Tag::Strong => self.bold += 1,
            Tag::Image { .. } => self.in_image = true,
            Tag::Table(_) => {
                self.finish_paragraph();
                self.table = Some(TableState::default());
            }
            Tag::TableHead => {
                if let Some(table) = &mut self.table {
                    table.head = true;
                    table.row = Vec::new();
                }
                self.bold += 1;
            }
            Tag::TableRow => {
                if let Some(table) = &mut self.table {
                    table.row = Vec::new();
                }
            }
            Tag::TableCell => {
                if let Some(table) = &mut self.table {
                    table.row.push(Vec::new());
                }
            }
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Heading(_) | TagEnd::Paragraph | TagEnd::Item => {
                if self.table.is_none() {
                    // A tight item has its text with no paragraph around it: the item's end closes it.
                    self.finish_paragraph();
                }
            }
            TagEnd::BlockQuote(_) => {
                self.finish_paragraph();
                self.quote = self.quote.saturating_sub(1);
            }
            TagEnd::CodeBlock => {
                self.finish_paragraph();
                self.in_code_block = false;
            }
            TagEnd::List(_) => {
                self.finish_paragraph();
                self.lists.pop();
            }
            TagEnd::Emphasis => self.italic = self.italic.saturating_sub(1),
            TagEnd::Strong => self.bold = self.bold.saturating_sub(1),
            TagEnd::Image => self.in_image = false,
            TagEnd::TableHead => {
                self.bold = self.bold.saturating_sub(1);
                if let Some(table) = &mut self.table {
                    let row = std::mem::take(&mut table.row);
                    table.rows.push(row);
                    table.head = false;
                }
            }
            TagEnd::TableRow => {
                if let Some(table) = &mut self.table {
                    let row = std::mem::take(&mut table.row);
                    table.rows.push(row);
                }
            }
            TagEnd::Table => self.finish_table(),
            _ => {}
        }
    }

    fn finish_table(&mut self) {
        let Some(state) = self.table.take() else {
            return;
        };
        let width = state.rows.iter().map(Vec::len).max().unwrap_or(0);
        if width == 0 {
            return;
        }
        let mut rows = Vec::new();
        for (index, cells) in state.rows.into_iter().enumerate() {
            let mut table_cells = Vec::new();
            for column in 0..width {
                let mut paragraph = Paragraph::new();
                for run in cells.get(column).cloned().unwrap_or_default() {
                    paragraph = paragraph.add_run(run);
                }
                let mut cell = TableCell::new().add_paragraph(paragraph);
                if index == 0 {
                    cell = cell.shading(Shading::new().shd_type(ShdType::Clear).fill("D9E2F3"));
                }
                table_cells.push(cell);
            }
            rows.push(TableRow::new(table_cells));
        }
        let table = Table::new(rows)
            .set_borders(TableBorders::new())
            .align(docx_rs::TableAlignmentType::Left);
        let docx = std::mem::take(&mut self.docx);
        self.docx = docx.add_table(table);
        // An empty paragraph after a table keeps Word from gluing the next block to it.
        self.push(Paragraph::new());
        self.tables += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::build;

    #[test]
    fn markdown_becomes_a_document_that_reads_back() {
        let markdown = "# Market study\n\nFirst **bold** and *italic* text.\n\n- one\n- two\n  - nested\n\n1. first\n2. second\n\n\
                        | Country | Yield |\n|---|---|\n| Benin | 8% |\n\n> a quote\n\n```\ncode line\n```\n\n\\newpage\n\n## End\n";
        let (bytes, summary) = build(markdown, Some("Report")).unwrap();
        assert!(bytes.starts_with(b"PK"));
        assert!(summary.contains("1 tables"), "{summary}");
        let office =
            seshat_tools_files::fs::office::read(seshat_tools_files::fs::office::OfficeKind::Docx, &bytes).unwrap();
        let text = office.text;
        assert!(text.contains("# Report"), "{text}");
        assert!(text.contains("# Market study"), "{text}");
        assert!(text.contains("First bold and italic text."), "{text}");
        assert!(
            text.contains("- one") && text.contains("- two") && text.contains("nested"),
            "{text}"
        );
        assert!(text.contains("- first") && text.contains("- second"), "{text}");
        assert!(
            text.contains("| Country | Yield |") && text.contains("| Benin | 8% |"),
            "{text}"
        );
        assert!(text.contains("a quote") && text.contains("code line"), "{text}");
        assert!(text.contains("## End"), "{text}");
    }

    #[test]
    fn an_empty_document_is_refused() {
        assert!(build("  \n", None).unwrap_err().contains("nothing to write"));
        assert!(build("", Some("Only a title")).is_ok());
    }
}
