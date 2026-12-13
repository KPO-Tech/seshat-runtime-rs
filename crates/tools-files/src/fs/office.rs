//! Word, Excel and `PowerPoint` files (Office Open XML: DOCX, XLSX, PPTX) as text for `read_file`.
//!
//! The three formats are zip files of XML parts. Only what the model needs is read: a document's headings, paragraphs,
//! lists and tables; a workbook's sheets as tables with the formulas next to their values; a deck's slides with their
//! titles, text, tables, chart data, picture descriptions and speaker notes. Nothing is executed, no external part is
//! fetched, and every part read is bounded (a zip bomb is refused, a DTD is refused by the XML reader).
//!
//! Go reference: `internal/officetext`.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::{Cursor, Read};

use roxmltree::{Document, Node};

/// The most one part of the package may hold once unzipped.
const MAX_PART_BYTES: u64 = 64 * 1024 * 1024;
/// Rows of one sheet that are shown.
const MAX_ROWS: usize = 5_000;
/// Columns of one sheet that are shown.
const MAX_COLUMNS: usize = 200;

const NS_RELATIONSHIPS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

/// Which Office format a file is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OfficeKind {
    Docx,
    Xlsx,
    Pptx,
}

/// What a file holds, as text.
#[derive(Debug)]
pub struct Office {
    pub text: String,
    /// The text of each page (each slide of a deck) when the file has pages; empty for the other files.
    pub pages: Vec<String>,
    /// One line about the file: its kind and what it holds, for the header of the answer.
    pub summary: String,
}

/// The Office format of `bytes`, from the parts of its zip; `None` when it is not one.
#[must_use]
pub fn kind_of(bytes: &[u8]) -> Option<OfficeKind> {
    if !bytes.starts_with(b"PK\x03\x04") {
        return None;
    }
    let package = Package::open(bytes).ok()?;
    if package.has("word/document.xml") {
        Some(OfficeKind::Docx)
    } else if package.has("xl/workbook.xml") {
        Some(OfficeKind::Xlsx)
    } else if package.has("ppt/presentation.xml") {
        Some(OfficeKind::Pptx)
    } else {
        None
    }
}

/// The text of the file in `bytes`.
///
/// # Errors
///
/// What made the file unreadable (not a valid package, a part too large, a part that is not XML).
pub fn read(kind: OfficeKind, bytes: &[u8]) -> Result<Office, String> {
    let mut package = Package::open(bytes)?;
    match kind {
        OfficeKind::Docx => docx(&mut package),
        OfficeKind::Xlsx => xlsx(&mut package),
        OfficeKind::Pptx => pptx(&mut package),
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// The package

struct Package<'a> {
    zip: zip::ZipArchive<Cursor<&'a [u8]>>,
}

impl<'a> Package<'a> {
    fn open(bytes: &'a [u8]) -> Result<Self, String> {
        let zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|error| format!("not a valid package: {error}"))?;
        Ok(Self { zip })
    }

    fn has(&self, name: &str) -> bool {
        self.zip.index_for_name(name).is_some()
    }

    /// A part as text, at most `MAX_PART_BYTES` of it.
    fn text(&mut self, name: &str) -> Result<String, String> {
        let file = self.zip.by_name(name).map_err(|error| format!("`{name}`: {error}"))?;
        let mut text = String::new();
        let read = file
            .take(MAX_PART_BYTES + 1)
            .read_to_string(&mut text)
            .map_err(|error| format!("`{name}` could not be read: {error}"))?;
        if read as u64 > MAX_PART_BYTES {
            return Err(format!("`{name}` is larger than {MAX_PART_BYTES} bytes once unzipped"));
        }
        Ok(text)
    }

    /// The relationships of a part: id to the full name of the part it points to.
    fn relationships(&mut self, part: &str) -> HashMap<String, String> {
        let (directory, file) = part.rsplit_once('/').unwrap_or(("", part));
        let name = if directory.is_empty() {
            format!("_rels/{file}.rels")
        } else {
            format!("{directory}/_rels/{file}.rels")
        };
        let Ok(text) = self.text(&name) else {
            return HashMap::new();
        };
        let Ok(document) = Document::parse(&text) else {
            return HashMap::new();
        };
        document
            .descendants()
            .filter(|node| is(*node, "Relationship"))
            .filter(|node| node.attribute("TargetMode") != Some("External"))
            .filter_map(|node| {
                let id = node.attribute("Id")?;
                let target = node.attribute("Target")?;
                Some((id.to_owned(), join(directory, target)))
            })
            .collect()
    }
}

/// `target` (as a relationship gives it) next to the part in `directory`, as a package name.
fn join(directory: &str, target: &str) -> String {
    let mut parts: Vec<&str> = if target.starts_with('/') {
        Vec::new()
    } else {
        directory.split('/').filter(|part| !part.is_empty()).collect()
    };
    for part in target.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}

fn parse(text: &str) -> Result<Document<'_>, String> {
    Document::parse(text).map_err(|error| format!("a part is not valid XML: {error}"))
}

// ---------------------------------------------------------------------------------------------------------------------
// XML helpers (names are compared without their prefix: `w:p` and `p` are the same here)

fn is(node: Node, name: &str) -> bool {
    node.is_element() && node.tag_name().name() == name
}

fn children<'a, 'input: 'a>(node: Node<'a, 'input>, name: &'a str) -> impl Iterator<Item = Node<'a, 'input>> {
    node.children().filter(move |child| is(*child, name))
}

fn child<'a, 'input>(node: Node<'a, 'input>, name: &str) -> Option<Node<'a, 'input>> {
    node.children().find(|child| is(*child, name))
}

fn attribute<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    node.attributes()
        .find(|attribute| attribute.name() == name)
        .map(|attribute| attribute.value())
}

/// The `r:id` of an element.
fn relationship_id<'a>(node: Node<'a, '_>) -> Option<&'a str> {
    node.attribute((NS_RELATIONSHIPS, "id"))
}

/// Whether the node sits in a fallback copy of content (`mc:Fallback`), which repeats what the choice shows.
fn in_fallback(node: Node) -> bool {
    node.ancestors().any(|ancestor| is(ancestor, "Fallback"))
}

/// Markdown cell: the pipe and the line breaks cannot be in it.
fn cell(text: &str) -> String {
    text.replace('|', "\\|").replace(['\n', '\r'], " ").trim().to_owned()
}

/// A Markdown table: the first row is the header.
fn table(rows: &[Vec<String>]) -> String {
    let width = rows.iter().map(Vec::len).max().unwrap_or(0);
    if width == 0 {
        return String::new();
    }
    let mut out = String::new();
    for (index, row) in rows.iter().enumerate() {
        out.push('|');
        for column in 0..width {
            let _ = write!(out, " {} |", row.get(column).map_or("", String::as_str));
        }
        out.push('\n');
        if index == 0 {
            out.push('|');
            for _ in 0..width {
                out.push_str(" --- |");
            }
            out.push('\n');
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------------------------------
// Word

#[derive(Default)]
struct DocxCounts {
    paragraphs: usize,
    tables: usize,
}

fn docx(package: &mut Package) -> Result<Office, String> {
    let styles = heading_styles(package);
    let xml = package.text("word/document.xml")?;
    let document = parse(&xml)?;
    let body = child(document.root_element(), "body").ok_or("the document has no body")?;
    let mut out = String::new();
    let mut counts = DocxCounts::default();
    let mut after_list = false;
    word_blocks(body, &styles, &mut out, &mut counts, &mut after_list);
    Ok(Office {
        text: out.trim().to_owned(),
        pages: Vec::new(),
        summary: format!(
            "Word document, {} paragraphs, {} tables",
            counts.paragraphs, counts.tables
        ),
    })
}

/// The heading level of each paragraph style of the document (`word/styles.xml`), by style id.
fn heading_styles(package: &mut Package) -> HashMap<String, usize> {
    let mut levels = HashMap::new();
    let Ok(text) = package.text("word/styles.xml") else {
        return levels;
    };
    let Ok(document) = Document::parse(&text) else {
        return levels;
    };
    let styles: Vec<Node> = document.descendants().filter(|node| is(*node, "style")).collect();
    let mut names: HashMap<&str, (String, Option<&str>)> = HashMap::new();
    for style in &styles {
        let Some(id) = attribute(*style, "styleId") else {
            continue;
        };
        let name = child(*style, "name")
            .and_then(|name| attribute(name, "val"))
            .unwrap_or("")
            .to_ascii_lowercase();
        let based_on = child(*style, "basedOn").and_then(|based| attribute(based, "val"));
        names.insert(id, (name, based_on));
    }
    for id in names.keys() {
        let mut current = *id;
        for _ in 0..6 {
            let Some((name, based_on)) = names.get(current) else {
                break;
            };
            if let Some(level) = heading_level(name).or_else(|| heading_level(&current.to_ascii_lowercase())) {
                levels.insert((*id).to_owned(), level);
                break;
            }
            match based_on {
                Some(next) => current = next,
                None => break,
            }
        }
    }
    levels
}

/// The level a style name stands for (`heading 2` is 2, `title` is 1).
fn heading_level(name: &str) -> Option<usize> {
    let name = name.trim();
    if name == "title" {
        return Some(1);
    }
    let rest = name.strip_prefix("heading")?.trim();
    rest.parse::<usize>().ok().filter(|level| (1..=6).contains(level))
}

fn word_blocks(
    parent: Node,
    styles: &HashMap<String, usize>,
    out: &mut String,
    counts: &mut DocxCounts,
    after_list: &mut bool,
) {
    for node in parent.children().filter(Node::is_element) {
        match node.tag_name().name() {
            "p" => {
                let text = word_paragraph(node);
                if text.trim().is_empty() {
                    continue;
                }
                counts.paragraphs += 1;
                let properties = child(node, "pPr");
                let style = properties
                    .and_then(|properties| child(properties, "pStyle"))
                    .and_then(|style| attribute(style, "val"));
                let outline = properties
                    .and_then(|properties| child(properties, "outlineLvl"))
                    .and_then(|level| attribute(level, "val"))
                    .and_then(|level| level.parse::<usize>().ok())
                    .map(|level| level + 1);
                let heading = style.and_then(|style| styles.get(style).copied()).or(outline);
                let list = properties
                    .and_then(|properties| child(properties, "numPr"))
                    .filter(|numbering| {
                        child(*numbering, "numId")
                            .and_then(|id| attribute(id, "val"))
                            .is_some_and(|id| id != "0")
                    });
                if let Some(level) = heading {
                    let _ = write!(out, "\n{} {}\n\n", "#".repeat(level.min(6)), text.trim());
                    *after_list = false;
                } else if let Some(numbering) = list {
                    let depth = child(numbering, "ilvl")
                        .and_then(|level| attribute(level, "val"))
                        .and_then(|level| level.parse::<usize>().ok())
                        .unwrap_or(0);
                    if !*after_list {
                        out.push('\n');
                    }
                    let _ = writeln!(out, "{}- {}", "  ".repeat(depth.min(8)), text.trim());
                    *after_list = true;
                } else {
                    if *after_list {
                        out.push('\n');
                    }
                    let _ = write!(out, "{}\n\n", text.trim());
                    *after_list = false;
                }
            }
            "tbl" => {
                counts.tables += 1;
                if *after_list {
                    out.push('\n');
                    *after_list = false;
                }
                out.push_str(&word_table(node));
                out.push('\n');
            }
            "sdt" => {
                for content in children(node, "sdtContent") {
                    word_blocks(content, styles, out, counts, after_list);
                }
            }
            _ => {}
        }
    }
}

/// The text of a paragraph: its runs, tabs and line breaks, without the copies in fallbacks.
fn word_paragraph(paragraph: Node) -> String {
    let mut text = String::new();
    for node in paragraph.descendants().filter(Node::is_element) {
        if in_fallback(node) {
            continue;
        }
        match node.tag_name().name() {
            "t" => text.push_str(node.text().unwrap_or("")),
            "tab" if node.parent().is_some_and(|parent| is(parent, "r")) => text.push('\t'),
            "br" | "cr" => text.push(if attribute(node, "type") == Some("page") {
                ' '
            } else {
                '\n'
            }),
            _ => {}
        }
    }
    text
}

fn word_table(table_node: Node) -> String {
    let mut rows: Vec<Vec<String>> = Vec::new();
    for row in children(table_node, "tr") {
        let mut cells = Vec::new();
        for cell_node in children(row, "tc") {
            let text = cell_node
                .descendants()
                .filter(|node| is(*node, "p") && !in_fallback(*node))
                .map(word_paragraph)
                .filter(|paragraph| !paragraph.trim().is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            cells.push(cell(&text));
            let span = child(cell_node, "tcPr")
                .and_then(|properties| child(properties, "gridSpan"))
                .and_then(|span| attribute(span, "val"))
                .and_then(|span| span.parse::<usize>().ok())
                .unwrap_or(1);
            for _ in 1..span.min(MAX_COLUMNS) {
                cells.push(String::new());
            }
        }
        rows.push(cells);
    }
    table(&rows)
}

// ---------------------------------------------------------------------------------------------------------------------
// Excel

fn xlsx(package: &mut Package) -> Result<Office, String> {
    let workbook_xml = package.text("xl/workbook.xml")?;
    let workbook = parse(&workbook_xml)?;
    let relationships = package.relationships("xl/workbook.xml");
    let shared = shared_strings(package);
    let mut out = String::new();
    let mut sheets = 0;
    let mut cells_total = 0;
    for sheet in workbook.descendants().filter(|node| is(*node, "sheet")) {
        let name = attribute(sheet, "name").unwrap_or("sheet");
        let hidden = attribute(sheet, "state").is_some_and(|state| state != "visible");
        let Some(part) = relationship_id(sheet).and_then(|id| relationships.get(id)) else {
            continue;
        };
        sheets += 1;
        let _ = write!(out, "## Sheet: {name}");
        if hidden {
            out.push_str(" (hidden)");
        }
        out.push_str("\n\n");
        match package.text(part) {
            Ok(xml) => match parse(&xml) {
                Ok(document) => cells_total += sheet_table(&document, &shared, &mut out),
                Err(why) => {
                    let _ = writeln!(out, "(could not be read: {why})");
                }
            },
            Err(why) => {
                let _ = writeln!(out, "(could not be read: {why})");
            }
        }
        out.push('\n');
    }
    if sheets == 0 {
        return Err("the workbook has no sheet".to_owned());
    }
    Ok(Office {
        text: out.trim().to_owned(),
        pages: Vec::new(),
        summary: format!(
            "Excel workbook, {sheets} sheets, {cells_total} cells; a formula is shown as `value [=formula]`, dates as \
             Excel serial numbers"
        ),
    })
}

fn shared_strings(package: &mut Package) -> Vec<String> {
    let Ok(text) = package.text("xl/sharedStrings.xml") else {
        return Vec::new();
    };
    let Ok(document) = Document::parse(&text) else {
        return Vec::new();
    };
    document
        .root_element()
        .children()
        .filter(|node| is(*node, "si"))
        .map(|item| rich_text(item))
        .collect()
}

/// The text of a shared or inline string: its runs, without the phonetic guide.
fn rich_text(item: Node) -> String {
    item.descendants()
        .filter(|node| is(*node, "t"))
        .filter(|node| !node.ancestors().any(|ancestor| is(ancestor, "rPh")))
        .map(|node| node.text().unwrap_or(""))
        .collect()
}

/// The 0-based column of a cell reference such as `AB12`.
fn column_of(reference: &str) -> Option<usize> {
    let letters: Vec<u8> = reference
        .bytes()
        .take_while(u8::is_ascii_alphabetic)
        .map(|byte| byte.to_ascii_uppercase())
        .collect();
    if letters.is_empty() {
        return None;
    }
    let mut column = 0usize;
    for letter in letters {
        column = column.checked_mul(26)?.checked_add(usize::from(letter - b'A') + 1)?;
    }
    Some(column - 1)
}

/// The letters of a 0-based column.
fn column_name(mut column: usize) -> String {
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

/// A sheet as a table (a first column of row numbers, the columns named as in Excel); returns the cells it holds.
fn sheet_table(document: &Document, shared: &[String], out: &mut String) -> usize {
    let mut rows: Vec<(usize, Vec<(usize, String)>)> = Vec::new();
    let mut last_row = 0usize;
    let mut width = 0usize;
    let mut count = 0usize;
    let mut cut = false;
    for row in document.descendants().filter(|node| is(*node, "row")) {
        let number = attribute(row, "r")
            .and_then(|number| number.parse::<usize>().ok())
            .unwrap_or(last_row + 1);
        last_row = number;
        let mut cells = Vec::new();
        for (position, cell_node) in children(row, "c").enumerate() {
            let column = attribute(cell_node, "r").and_then(column_of).unwrap_or(position);
            if column >= MAX_COLUMNS {
                cut = true;
                continue;
            }
            let value = cell_value(cell_node, shared);
            if value.is_empty() {
                continue;
            }
            width = width.max(column + 1);
            count += 1;
            cells.push((column, cell(&value)));
        }
        if cells.is_empty() {
            continue;
        }
        if rows.len() >= MAX_ROWS {
            cut = true;
            break;
        }
        rows.push((number, cells));
    }
    if rows.is_empty() {
        out.push_str("(empty)\n");
        return 0;
    }
    out.push_str("| row |");
    for column in 0..width {
        let _ = write!(out, " {} |", column_name(column));
    }
    out.push_str("\n| --- |");
    for _ in 0..width {
        out.push_str(" --- |");
    }
    out.push('\n');
    for (number, cells) in &rows {
        let _ = write!(out, "| {number} |");
        for column in 0..width {
            let value = cells
                .iter()
                .find(|(candidate, _)| *candidate == column)
                .map_or("", |(_, value)| value.as_str());
            let _ = write!(out, " {value} |");
        }
        out.push('\n');
    }
    if cut {
        let _ = writeln!(
            out,
            "\n(cut: only the first {MAX_ROWS} non-empty rows and {MAX_COLUMNS} columns are shown)"
        );
    }
    count
}

/// What a cell shows, and its formula after it when it has one.
fn cell_value(cell_node: Node, shared: &[String]) -> String {
    let raw = child(cell_node, "v").and_then(|value| value.text()).unwrap_or("");
    let value = match attribute(cell_node, "t").unwrap_or("n") {
        "s" => raw
            .trim()
            .parse::<usize>()
            .ok()
            .and_then(|index| shared.get(index))
            .cloned()
            .unwrap_or_default(),
        "inlineStr" => child(cell_node, "is").map(rich_text).unwrap_or_default(),
        "b" => if raw.trim() == "1" { "TRUE" } else { "FALSE" }.to_owned(),
        _ => raw.to_owned(),
    };
    let formula = child(cell_node, "f")
        .and_then(|formula| formula.text())
        .map(str::trim)
        .filter(|formula| !formula.is_empty());
    match formula {
        Some(formula) if value.is_empty() => format!("[={formula}]"),
        Some(formula) => format!("{value} [={formula}]"),
        None => value,
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// PowerPoint

fn pptx(package: &mut Package) -> Result<Office, String> {
    let presentation_xml = package.text("ppt/presentation.xml")?;
    let presentation = parse(&presentation_xml)?;
    let relationships = package.relationships("ppt/presentation.xml");
    let slides: Vec<String> = presentation
        .descendants()
        .filter(|node| is(*node, "sldId"))
        .filter_map(|node| relationship_id(node).and_then(|id| relationships.get(id)).cloned())
        .collect();
    if slides.is_empty() {
        return Err("the presentation has no slide".to_owned());
    }
    let mut pages = Vec::new();
    for (index, part) in slides.iter().enumerate() {
        pages.push(match slide(package, part, index + 1) {
            Ok(text) => text,
            Err(why) => format!("## Slide {}\n\n(could not be read: {why})\n\n", index + 1),
        });
    }
    Ok(Office {
        text: pages.concat().trim().to_owned(),
        pages,
        summary: format!("PowerPoint presentation, {} slides", slides.len()),
    })
}

fn slide(package: &mut Package, part: &str, number: usize) -> Result<String, String> {
    let xml = package.text(part)?;
    let document = parse(&xml)?;
    let relationships = package.relationships(part);
    let tree = document
        .descendants()
        .find(|node| is(*node, "spTree"))
        .ok_or("the slide has no shape tree")?;
    let mut title = String::new();
    let mut body = String::new();
    slide_shapes(package, &relationships, tree, &mut title, &mut body);
    let mut out = String::new();
    if title.is_empty() {
        let _ = write!(out, "## Slide {number}\n\n");
    } else {
        let _ = write!(out, "## Slide {number}: {}\n\n", title.trim());
    }
    out.push_str(&body);
    if let Some(notes) = relationships
        .values()
        .find(|target| target.contains("notesSlides/"))
        .cloned()
        .and_then(|notes| notes_text(package, &notes))
    {
        let _ = write!(out, "Speaker notes: {notes}\n\n");
    }
    Ok(out)
}

fn slide_shapes(
    package: &mut Package,
    relationships: &HashMap<String, String>,
    parent: Node,
    title: &mut String,
    body: &mut String,
) {
    for node in parent.children().filter(Node::is_element) {
        match node.tag_name().name() {
            "sp" => {
                let kind = placeholder(node);
                if matches!(kind, Some("sldNum" | "ftr" | "dt" | "hdr")) {
                    continue;
                }
                let paragraphs = shape_paragraphs(node);
                if paragraphs.is_empty() {
                    continue;
                }
                if matches!(kind, Some("title" | "ctrTitle")) && title.is_empty() {
                    *title = paragraphs.join(" ");
                } else if paragraphs.len() == 1 {
                    let _ = write!(body, "{}\n\n", paragraphs[0]);
                } else {
                    for paragraph in &paragraphs {
                        let _ = writeln!(body, "- {paragraph}");
                    }
                    body.push('\n');
                }
            }
            "graphicFrame" => {
                if let Some(grid) = node.descendants().find(|node| is(*node, "tbl")) {
                    let rows: Vec<Vec<String>> = children(grid, "tr")
                        .map(|row| {
                            children(row, "tc")
                                .map(|cell_node| cell(&shape_paragraphs(cell_node).join(" ")))
                                .collect()
                        })
                        .collect();
                    body.push_str(&table(&rows));
                    body.push('\n');
                } else if let Some(chart) = node.descendants().find(|node| is(*node, "chart")) {
                    let part = relationship_id(chart).and_then(|id| relationships.get(id));
                    if let Some(text) = part.and_then(|part| chart_text(package, part)) {
                        body.push_str(&text);
                        body.push('\n');
                    }
                }
            }
            "pic" => {
                let description = node
                    .descendants()
                    .find(|node| is(*node, "cNvPr"))
                    .and_then(|properties| attribute(properties, "descr"))
                    .map(str::trim)
                    .filter(|description| !description.is_empty());
                match description {
                    Some(description) => {
                        let _ = write!(body, "[picture: {description}]\n\n");
                    }
                    None => body.push_str("[picture]\n\n"),
                }
            }
            "grpSp" => slide_shapes(package, relationships, node, title, body),
            _ => {}
        }
    }
}

/// The type of the placeholder a shape is (`title`, `body`...), if it is one.
fn placeholder<'a>(shape: Node<'a, '_>) -> Option<&'a str> {
    shape
        .descendants()
        .find(|node| is(*node, "ph"))
        .map(|node| attribute(node, "type").unwrap_or("body"))
}

/// The paragraphs of the text of a shape or a table cell, the empty ones left out.
fn shape_paragraphs(shape: Node) -> Vec<String> {
    shape
        .descendants()
        .filter(|node| is(*node, "p"))
        .map(|paragraph| {
            let mut text = String::new();
            for node in paragraph.descendants().filter(Node::is_element) {
                match node.tag_name().name() {
                    "t" => text.push_str(node.text().unwrap_or("")),
                    "br" => text.push(' '),
                    _ => {}
                }
            }
            text.trim().to_owned()
        })
        .filter(|text| !text.is_empty())
        .collect()
}

fn notes_text(package: &mut Package, part: &str) -> Option<String> {
    let xml = package.text(part).ok()?;
    let document = Document::parse(&xml).ok()?;
    let paragraphs: Vec<String> = document
        .descendants()
        .filter(|node| is(*node, "sp") && placeholder(*node) == Some("body"))
        .flat_map(shape_paragraphs)
        .collect();
    (!paragraphs.is_empty()).then(|| paragraphs.join(" "))
}

/// A chart as text: its title and a table of its series.
fn chart_text(package: &mut Package, part: &str) -> Option<String> {
    let xml = package.text(part).ok()?;
    let document = Document::parse(&xml).ok()?;
    let values = |node: Node, name: &str| -> Vec<String> {
        child(node, name)
            .map(|holder| {
                holder
                    .descendants()
                    .filter(|node| is(*node, "v"))
                    .map(|node| node.text().unwrap_or("").to_owned())
                    .collect()
            })
            .unwrap_or_default()
    };
    let title = document
        .descendants()
        .find(|node| is(*node, "title"))
        .map(|title| {
            title
                .descendants()
                .filter(|node| is(*node, "t"))
                .map(|node| node.text().unwrap_or(""))
                .collect::<String>()
        })
        .unwrap_or_default();
    let series: Vec<Node> = document.descendants().filter(|node| is(*node, "ser")).collect();
    if series.is_empty() {
        return None;
    }
    let categories = values(series[0], "cat");
    let mut header = vec![String::new()];
    let mut columns: Vec<Vec<String>> = Vec::new();
    for (index, serie) in series.iter().enumerate() {
        let name = child(*serie, "tx")
            .and_then(|tx| tx.descendants().find(|node| is(*node, "v")))
            .and_then(|node| node.text())
            .map_or_else(|| format!("series {}", index + 1), str::to_owned);
        header.push(cell(&name));
        columns.push(values(*serie, "val"));
    }
    let height = categories.len().max(columns.iter().map(Vec::len).max().unwrap_or(0));
    let mut rows = vec![header];
    for line in 0..height {
        let mut row = vec![cell(categories.get(line).map_or("", String::as_str))];
        for column in &columns {
            row.push(cell(column.get(line).map_or("", String::as_str)));
        }
        rows.push(row);
    }
    let mut out = String::new();
    if title.trim().is_empty() {
        out.push_str("[chart]\n");
    } else {
        let _ = writeln!(out, "[chart: {}]", title.trim());
    }
    out.push_str(&table(&rows));
    Some(out)
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use super::{OfficeKind, column_name, column_of, join, kind_of, read};

    fn package(parts: &[(&str, &str)]) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        for (name, text) in parts {
            writer.start_file(*name, options).unwrap();
            writer.write_all(text.as_bytes()).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    #[test]
    fn column_letters_go_both_ways() {
        assert_eq!(column_of("A1"), Some(0));
        assert_eq!(column_of("Z9"), Some(25));
        assert_eq!(column_of("AB12"), Some(27));
        assert_eq!(column_of("12"), None);
        assert_eq!(column_name(0), "A");
        assert_eq!(column_name(25), "Z");
        assert_eq!(column_name(26), "AA");
        assert_eq!(column_name(27), "AB");
    }

    #[test]
    fn targets_are_joined_to_their_directory() {
        assert_eq!(join("xl", "worksheets/sheet1.xml"), "xl/worksheets/sheet1.xml");
        assert_eq!(join("ppt/slides", "../notesSlides/n1.xml"), "ppt/notesSlides/n1.xml");
        assert_eq!(join("xl", "/xl/sharedStrings.xml"), "xl/sharedStrings.xml");
    }

    #[test]
    fn a_zip_that_is_not_office_is_not_office() {
        assert_eq!(kind_of(&package(&[("a.txt", "x")])), None);
        assert_eq!(kind_of(b"not a zip"), None);
    }

    const W: &str = "xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"";

    #[test]
    fn a_word_document_gives_headings_lists_and_tables() {
        let styles =
            format!("<w:styles {W}><w:style w:styleId=\"Titre1\"><w:name w:val=\"heading 1\"/></w:style></w:styles>");
        let document = format!(
            "<w:document {W}><w:body>\
             <w:p><w:pPr><w:pStyle w:val=\"Titre1\"/></w:pPr><w:r><w:t>Market</w:t></w:r></w:p>\
             <w:p><w:r><w:t>First</w:t></w:r><w:r><w:t xml:space=\"preserve\"> paragraph</w:t></w:r></w:p>\
             <w:p><w:pPr><w:numPr><w:ilvl w:val=\"1\"/><w:numId w:val=\"3\"/></w:numPr></w:pPr><w:r><w:t>point</w:t></w:r></w:p>\
             <w:tbl><w:tr><w:tc><w:p><w:r><w:t>Country</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>Price</w:t></w:r></w:p></w:tc></w:tr>\
             <w:tr><w:tc><w:p><w:r><w:t>Benin</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>10 | 12</w:t></w:r></w:p></w:tc></w:tr></w:tbl>\
             </w:body></w:document>"
        );
        let bytes = package(&[("word/document.xml", &document), ("word/styles.xml", &styles)]);
        assert_eq!(kind_of(&bytes), Some(OfficeKind::Docx));
        let office = read(OfficeKind::Docx, &bytes).unwrap();
        assert!(office.text.contains("# Market"), "{}", office.text);
        assert!(office.text.contains("First paragraph"), "{}", office.text);
        assert!(office.text.contains("  - point"), "{}", office.text);
        assert!(office.text.contains("| Country | Price |"), "{}", office.text);
        assert!(office.text.contains("| Benin | 10 \\| 12 |"), "{}", office.text);
        assert!(office.summary.contains("3 paragraphs") && office.summary.contains("1 tables"));
    }

    #[test]
    fn a_workbook_gives_sheets_with_values_and_formulas() {
        let workbook = "<workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" \
             xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">\
             <sheets><sheet name=\"Plan\" sheetId=\"1\" r:id=\"rId1\"/></sheets></workbook>";
        let rels = "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
             <Relationship Id=\"rId1\" Type=\"x\" Target=\"worksheets/sheet1.xml\"/></Relationships>";
        let strings = "<sst xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">\
             <si><t>Capital</t></si><si><r><t>Net</t></r><r><t> profit</t></r></si></sst>";
        let sheet = "<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData>\
             <row r=\"1\"><c r=\"A1\" t=\"s\"><v>0</v></c><c r=\"C1\" t=\"s\"><v>1</v></c></row>\
             <row r=\"2\"><c r=\"A2\"><v>100</v></c><c r=\"B2\"><f>A2*2</f><v>200</v></c><c r=\"C2\" t=\"b\"><v>1</v></c></row>\
             </sheetData></worksheet>";
        let bytes = package(&[
            ("xl/workbook.xml", workbook),
            ("xl/_rels/workbook.xml.rels", rels),
            ("xl/sharedStrings.xml", strings),
            ("xl/worksheets/sheet1.xml", sheet),
        ]);
        assert_eq!(kind_of(&bytes), Some(OfficeKind::Xlsx));
        let office = read(OfficeKind::Xlsx, &bytes).unwrap();
        assert!(office.text.contains("## Sheet: Plan"), "{}", office.text);
        assert!(office.text.contains("| row | A | B | C |"), "{}", office.text);
        assert!(
            office.text.contains("| 1 | Capital |  | Net profit |"),
            "{}",
            office.text
        );
        assert!(
            office.text.contains("| 2 | 100 | 200 [=A2*2] | TRUE |"),
            "{}",
            office.text
        );
    }

    #[test]
    fn a_deck_gives_titles_text_tables_notes_and_charts() {
        let presentation = "<p:presentation xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" \
             xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">\
             <p:sldIdLst><p:sldId id=\"256\" r:id=\"rId1\"/></p:sldIdLst></p:presentation>";
        let presentation_rels = "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
             <Relationship Id=\"rId1\" Type=\"x\" Target=\"slides/slide1.xml\"/></Relationships>";
        let slide = "<p:sld xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" \
             xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" \
             xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" \
             xmlns:c=\"http://schemas.openxmlformats.org/drawingml/2006/chart\"><p:cSld><p:spTree>\
             <p:sp><p:nvSpPr><p:nvPr><p:ph type=\"title\"/></p:nvPr></p:nvSpPr><p:txBody><a:p><a:r><a:t>Results</a:t></a:r></a:p></p:txBody></p:sp>\
             <p:sp><p:txBody><a:p><a:r><a:t>Yield is 8%</a:t></a:r></a:p><a:p><a:r><a:t>Risk is low</a:t></a:r></a:p></p:txBody></p:sp>\
             <p:pic><p:nvPicPr><p:cNvPr id=\"4\" descr=\"a map of Benin\"/></p:nvPicPr></p:pic>\
             <p:graphicFrame><a:graphic><a:graphicData><c:chart r:id=\"rId3\"/></a:graphicData></a:graphic></p:graphicFrame>\
             </p:spTree></p:cSld></p:sld>";
        let slide_rels = "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
             <Relationship Id=\"rId2\" Type=\"x\" Target=\"../notesSlides/notesSlide1.xml\"/>\
             <Relationship Id=\"rId3\" Type=\"x\" Target=\"../charts/chart1.xml\"/></Relationships>";
        let notes = "<p:notes xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" \
             xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><p:cSld><p:spTree>\
             <p:sp><p:nvSpPr><p:nvPr><p:ph type=\"body\"/></p:nvPr></p:nvSpPr><p:txBody><a:p><a:r><a:t>Say it slowly</a:t></a:r></a:p></p:txBody></p:sp>\
             </p:spTree></p:cSld></p:notes>";
        let chart = "<c:chartSpace xmlns:c=\"http://schemas.openxmlformats.org/drawingml/2006/chart\"><c:chart>\
             <c:ser><c:tx><c:strRef><c:strCache><c:pt><c:v>Yield</c:v></c:pt></c:strCache></c:strRef></c:tx>\
             <c:cat><c:strRef><c:strCache><c:pt><c:v>2024</c:v></c:pt><c:pt><c:v>2025</c:v></c:pt></c:strCache></c:strRef></c:cat>\
             <c:val><c:numRef><c:numCache><c:pt><c:v>7</c:v></c:pt><c:pt><c:v>8</c:v></c:pt></c:numCache></c:numRef></c:val></c:ser>\
             </c:chart></c:chartSpace>";
        let bytes = package(&[
            ("ppt/presentation.xml", presentation),
            ("ppt/_rels/presentation.xml.rels", presentation_rels),
            ("ppt/slides/slide1.xml", slide),
            ("ppt/slides/_rels/slide1.xml.rels", slide_rels),
            ("ppt/notesSlides/notesSlide1.xml", notes),
            ("ppt/charts/chart1.xml", chart),
        ]);
        assert_eq!(kind_of(&bytes), Some(OfficeKind::Pptx));
        let office = read(OfficeKind::Pptx, &bytes).unwrap();
        assert!(office.text.contains("## Slide 1: Results"), "{}", office.text);
        assert!(office.text.contains("- Yield is 8%"), "{}", office.text);
        assert!(office.text.contains("[picture: a map of Benin]"), "{}", office.text);
        assert!(office.text.contains("Speaker notes: Say it slowly"), "{}", office.text);
        assert!(office.text.contains("|  | Yield |"), "{}", office.text);
        assert!(office.text.contains("| 2025 | 8 |"), "{}", office.text);
    }
}
