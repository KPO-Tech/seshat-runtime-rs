//! `write_xlsx`: an Excel workbook from a description: sheets of cells, formulas, number formats, charts.

use std::collections::BTreeMap;

use rust_xlsxwriter::{Chart, ChartType, Format, Formula, Workbook, Worksheet};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use seshat_tools_calc::{self as calc, ErrorCode, Value};

use super::compute::Grid;
use super::{cell_ref, column_index, save};
use seshat_agent_tools::{ToolContext, ToolOutput, TypedTool};
use seshat_tools_files::fs::FileStates;
use seshat_tools_files::paths::{blocking, resolve};

/// The most cells one call writes.
const MAX_CELLS: usize = 1_000_000;
/// The most sheets in one workbook.
const MAX_SHEETS: usize = 50;

// The doc comments of these types are the schema the model reads, on every request: they are kept short, and the
// types carry plain comments (no `///`) so that no description is added for them.

/// Arguments of `write_xlsx`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WriteXlsxArgs {
    /// Path of the `.xlsx` file (replaced if there).
    pub path: String,
    /// The sheets, in order. With `update`, only the sheets that change.
    #[serde(default)]
    pub sheets: Vec<SheetSpec>,
    /// Change the workbook at `path` made by this tool: `sheets` replace those of the same name, or are added.
    #[serde(default)]
    pub update: bool,
    /// With `update`, the sheets to drop.
    #[serde(default)]
    pub remove_sheets: Vec<String>,
}

// One sheet.
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SheetSpec {
    /// Name, 31 characters at most.
    pub name: String,
    /// Rows from A1, the first is the header. A cell is a number, boolean, text or null; a text starting with `=`
    /// is a formula.
    pub rows: Vec<Vec<Cell>>,
    /// Number formats by column letter: `{"B": "#,##0", "C": "0.0%"}`.
    #[serde(default)]
    pub number_formats: BTreeMap<String, String>,
    /// Charts drawn from ranges of this sheet.
    #[serde(default)]
    pub charts: Vec<ChartSpec>,
}

// One cell.
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum Cell {
    Number(f64),
    Bool(bool),
    Text(String),
    Empty(()),
}

// A chart.
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChartSpec {
    /// column, bar, line, pie, area or scatter.
    pub kind: String,
    /// Title.
    pub title: Option<String>,
    /// Label cells: `A2:A7`.
    pub categories: String,
    /// One per column of values.
    pub series: Vec<SeriesSpec>,
    /// Top left cell: `H2`.
    pub at: String,
    /// Horizontal axis title.
    pub x_axis_title: Option<String>,
    /// Vertical axis title.
    pub y_axis_title: Option<String>,
}

// One series of a chart.
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SeriesSpec {
    /// Legend name.
    pub name: Option<String>,
    /// Value cells: `B2:B7`.
    pub values: String,
}

fn chart_type(kind: &str) -> Result<ChartType, String> {
    Ok(match kind.trim().to_ascii_lowercase().as_str() {
        "column" => ChartType::Column,
        "bar" => ChartType::Bar,
        "line" => ChartType::Line,
        "pie" => ChartType::Pie,
        "area" => ChartType::Area,
        "scatter" => ChartType::Scatter,
        other => {
            return Err(format!(
                "chart kind `{other}`: use column, bar, line, pie, area or scatter"
            ));
        }
    })
}

/// Writes an Excel workbook from a description.
#[derive(Clone, Debug, Default)]
pub struct WriteXlsx {
    states: FileStates,
}

impl WriteXlsx {
    /// The tool, sharing `states` with the other file tools.
    #[must_use]
    pub fn with_states(states: FileStates) -> Self {
        Self { states }
    }
}

impl TypedTool for WriteXlsx {
    type Args = WriteXlsxArgs;

    fn name(&self) -> &'static str {
        "write_xlsx"
    }

    fn description(&self) -> &'static str {
        "Create an Excel workbook (.xlsx), only when the person asks for a spreadsheet or Excel file. Sheets of rows of cells, live formulas (a text starting with `=`; Excel computes them, so the person can change the inputs), number formats, charts drawn from ranges of the sheet. The first row is the header. Keep inputs in cells and refer to them in formulas. A sheet name with spaces is quoted: `='My sheet'!B2`. To change a workbook made here, send only the changed sheets with `update: true`: do not send it all again. Check the file with read_file."
    }

    async fn run(&self, args: WriteXlsxArgs, ctx: &ToolContext) -> ToolOutput {
        let root = ctx.working_dir.clone();
        let states = self.states.clone();
        let path = args.path.clone();
        let written = blocking(move || {
            let target = match resolve(&root, &args.path) {
                Ok(target) => target,
                Err(message) => return ToolOutput::error(message),
            };
            let (sheets, kept) = match merged(&target, args) {
                Ok(merged) => merged,
                Err(message) => return ToolOutput::error(message),
            };
            match build(&sheets) {
                Ok((bytes, summary, mut notes)) => {
                    let saved = save(&target, &bytes, &states, &summary);
                    if saved.is_error {
                        return saved;
                    }
                    if let Some(kept) = kept {
                        notes.insert(0, format!("updated: {kept} sheets kept as they were, the others replaced or added"));
                    }
                    if let Err(message) = remember(&target, sheets) {
                        notes.push(format!("note: the description could not be kept for a later `update` ({message}): write the workbook whole next time"));
                    }
                    if notes.is_empty() {
                        saved
                    } else {
                        ToolOutput::text(format!("{}\n{}", saved.text_content(), notes.join("\n")))
                    }
                }
                Err(message) => ToolOutput::error(message),
            }
        })
        .await;
        self.states
            .after_write(ctx.working_dir.clone(), vec![path], written)
            .await
    }
}

/// Where the description of a workbook is kept for a later `update`: a hidden folder of the working directory, named after the
/// workbook's path. (An Excel file has no declared place for it, and an unknown part could make Excel report a repair.)
fn spec_file(target: &seshat_tools_files::paths::Target) -> std::path::PathBuf {
    let relative = target.path.strip_prefix(&target.root).unwrap_or(&target.path);
    // Reversible, so that `a/b.xlsx` and `a_b.xlsx` never share a file: `_` becomes `__`, a separator `_s`, a colon `_c`.
    let name: String = relative
        .to_string_lossy()
        .chars()
        .map(|c| match c {
            '_' => "__".to_owned(),
            '/' | '\\' => "_s".to_owned(),
            ':' => "_c".to_owned(),
            other => other.to_string(),
        })
        .collect();
    target.root.join(".seshat").join("xlsx").join(format!("{name}.json"))
}

/// What is kept for a later `update`: the sheets, and a stamp of the workbook file as this tool left it. A workbook changed since
/// (by the person in Excel, or by another tool) no longer matches its description, and an update from it would undo that change.
#[derive(Serialize, Deserialize)]
struct Saved {
    stamp: String,
    sheets: Vec<SheetSpec>,
}

/// Size and modification time of the file, which tell that it is the one this tool wrote.
fn stamp(path: &std::path::Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    let modified = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some(format!("{}-{}", meta.len(), modified.as_nanos()))
}

fn remember(target: &seshat_tools_files::paths::Target, sheets: Vec<SheetSpec>) -> Result<(), String> {
    let file = spec_file(target);
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let stamp = stamp(&target.path).ok_or_else(|| "the workbook cannot be read back".to_owned())?;
    let json = serde_json::to_vec(&Saved { stamp, sheets }).map_err(|error| error.to_string())?;
    std::fs::write(&file, json).map_err(|error| error.to_string())
}

/// The sheets to write: those of the call, or with `update` the saved sheets of the workbook with the call's replacing or
/// joining them. The second value is how many saved sheets stayed as they were (`None` when not updating).
fn merged(
    target: &seshat_tools_files::paths::Target,
    args: WriteXlsxArgs,
) -> Result<(Vec<SheetSpec>, Option<usize>), String> {
    if !args.update {
        if !args.remove_sheets.is_empty() {
            return Err("`remove_sheets` goes with `update: true`".to_owned());
        }
        return Ok((args.sheets, None));
    }
    let saved = std::fs::read(spec_file(target)).map_err(|_| {
        "`update` needs a workbook that this tool made in this working directory: it has none saved for that path, so write it whole"
            .to_owned()
    })?;
    let saved: Saved = serde_json::from_slice(&saved)
        .map_err(|_| "the saved description of that workbook cannot be read: write it whole".to_owned())?;
    if stamp(&target.path).as_deref() != Some(saved.stamp.as_str()) {
        return Err("that workbook was changed since this tool wrote it (by someone or another tool): an update would undo that, so write it whole, or read it first".to_owned());
    }
    let mut sheets = saved.sheets;
    let same = |a: &str, b: &str| a.trim().eq_ignore_ascii_case(b.trim());
    for name in &args.remove_sheets {
        let before = sheets.len();
        sheets.retain(|sheet| !same(&sheet.name, name));
        if sheets.len() == before {
            return Err(format!(
                "`remove_sheets`: there is no sheet `{name}` (it has {})",
                names(&sheets)
            ));
        }
    }
    let replaced_or_added = args.sheets.len();
    let mut kept = sheets.len();
    for new in args.sheets {
        match sheets.iter().position(|old| same(&old.name, &new.name)) {
            Some(at) => {
                sheets[at] = new;
                kept = kept.saturating_sub(1);
            }
            None => sheets.push(new),
        }
    }
    if replaced_or_added == 0 && args.remove_sheets.is_empty() {
        return Err("`update` with no `sheets` and no `remove_sheets` changes nothing".to_owned());
    }
    Ok((sheets, Some(kept)))
}

fn names(sheets: &[SheetSpec]) -> String {
    sheets
        .iter()
        .map(|sheet| format!("`{}`", sheet.name))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The bytes of the workbook and a line about it.
fn build(sheets: &[SheetSpec]) -> Result<(Vec<u8>, String, Vec<String>), String> {
    if sheets.is_empty() {
        return Err("`sheets` is empty: a workbook needs at least one sheet".to_owned());
    }
    if sheets.len() > MAX_SHEETS {
        return Err(format!("{} sheets: at most {MAX_SHEETS}", sheets.len()));
    }
    let total: usize = sheets
        .iter()
        .map(|sheet| sheet.rows.iter().map(Vec::len).sum::<usize>())
        .sum();
    if total > MAX_CELLS {
        return Err(format!("{total} cells: at most {MAX_CELLS} in one call"));
    }
    let mut workbook = Workbook::new();
    let grid = Grid::new(sheets);
    let mut formulas = 0;
    let mut unvalued: Vec<String> = Vec::new();
    let mut problems: Vec<String> = Vec::new();
    let mut notes = Vec::new();
    let mut charts = 0;
    for (index, spec) in sheets.iter().enumerate() {
        let sheet = workbook.add_worksheet();
        sheet
            .set_name(&spec.name)
            .map_err(|error| format!("the sheet name `{}` is refused: {error}", spec.name))?;
        let filled = fill(sheet, spec, index, &grid)?;
        formulas += filled.formulas;
        unvalued.extend(filled.unvalued);
        problems.extend(
            filled
                .problems
                .into_iter()
                .map(|problem| format!("`{}` {problem}", spec.name)),
        );
        if !filled.text_numbers.is_empty() {
            notes.push(format!(
                "warning: in `{}`, {} hold text that looks like a number: write numbers as numbers (1000000, 0.08) and use `number_formats` to show them as 1,000,000 or 8%; formulas that read text give #VALUE!",
                spec.name,
                filled.text_numbers.join(", ")
            ));
        }
        for chart in &spec.charts {
            insert_chart(sheet, &spec.name, chart)?;
            charts += 1;
        }
    }
    let bytes = workbook
        .save_to_buffer()
        .map_err(|error| format!("the workbook could not be built: {error}"))?;
    if !problems.is_empty() {
        notes.push(format!(
            "warning: formulas that give an error (fix them): {}",
            problems.iter().take(8).cloned().collect::<Vec<_>>().join("; ")
        ));
    }
    if !unvalued.is_empty() {
        notes.push(format!(
            "note: {} formulas use a function or a name this tool cannot compute ({}): they are written without a value, and Excel computes them when the file is opened.",
            unvalued.len(),
            unvalued.iter().take(3).cloned().collect::<Vec<_>>().join(", ")
        ));
    }
    Ok((
        bytes,
        format!(
            "Excel workbook, {} sheets, {total} cells, {formulas} formulas, {charts} charts",
            sheets.len()
        ),
        notes,
    ))
}

/// What writing a sheet found.
struct Filled {
    formulas: usize,
    /// Formulas the engine cannot compute (an unknown function or name), written without a value.
    unvalued: Vec<String>,
    /// Formulas that compute to an error: `B5 `=A5/0` gives #DIV/0!`.
    problems: Vec<String>,
    /// The cells (`A2`...) that hold a text that looks like a number, below the header.
    text_numbers: Vec<String>,
}

/// Whether a text is a number written as text: `1,000,000`, `1 000 000`, `8%`, `-3.5`.
fn looks_numeric(text: &str) -> bool {
    let trimmed: String = text
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '\u{a0}' && *c != '\u{202f}')
        .collect();
    let trimmed = trimmed.trim_end_matches('%');
    !trimmed.is_empty()
        && trimmed.chars().any(|c| c.is_ascii_digit())
        && trimmed
            .chars()
            .enumerate()
            .all(|(index, c)| c.is_ascii_digit() || matches!(c, '.' | ',') || (index == 0 && matches!(c, '-' | '+')))
}

/// Writes the cells, formats and widths of a sheet.
fn fill(sheet: &mut Worksheet, spec: &SheetSpec, index: usize, grid: &Grid) -> Result<Filled, String> {
    let mut formats = BTreeMap::new();
    for (letters, format) in &spec.number_formats {
        let column = column_index(letters).ok_or_else(|| format!("`{letters}` is not a column in `number_formats`"))?;
        formats.insert(column, Format::new().set_num_format(format));
    }
    let header = Format::new().set_bold();
    let mut formulas = 0;
    let mut unvalued = Vec::new();
    let mut problems = Vec::new();
    let mut text_numbers = Vec::new();
    for (row, cells) in spec.rows.iter().enumerate() {
        let row_number = u32::try_from(row).map_err(|_| "too many rows".to_owned())?;
        for (column, cell) in cells.iter().enumerate() {
            let column_number = u16::try_from(column).map_err(|_| "too many columns (at most 16 384)".to_owned())?;
            let format = if row == 0 {
                Some(&header)
            } else {
                formats.get(&column_number)
            };
            let at = || format!("`{}` row {}, column {}", spec.name, row + 1, column + 1);
            if let Some(text) = Grid::formula_of(cell) {
                formulas += 1;
                let reference = format!("{}{}", crate::column_name(column_number), row + 1);
                calc::parse(text).map_err(|why| format!("`{}` {reference}: the formula `{text}` {why}", spec.name))?;
                let stored = match grid.value(index, row_number, column_number) {
                    Value::Error(ErrorCode::Name) => {
                        unvalued.push(text.to_owned());
                        ErrorCode::Name.text().to_owned()
                    }
                    Value::Error(code) => {
                        problems.push(format!("{reference} `{text}` gives {code}"));
                        // A circular reference is stored as the nearest error a spreadsheet knows.
                        if code == ErrorCode::Circular {
                            ErrorCode::Ref
                        } else {
                            code
                        }
                        .text()
                        .to_owned()
                    }
                    other => other.shown(),
                };
                write_formula(
                    sheet,
                    row_number,
                    column_number,
                    Formula::new(text).set_result(stored),
                    format,
                )
                .map(|_| ())
                .map_err(|error| format!("{}: {error}", at()))?;
                continue;
            }
            let wrote = match cell {
                Cell::Empty(()) => continue,
                Cell::Number(number) => match format {
                    Some(format) => sheet.write_number_with_format(row_number, column_number, *number, format),
                    None => sheet.write_number(row_number, column_number, *number),
                },
                Cell::Bool(value) => sheet.write_boolean(row_number, column_number, *value),
                Cell::Text(text) => {
                    if row > 0 && looks_numeric(text) && text_numbers.len() < 8 {
                        text_numbers.push(format!("{}{}", crate::column_name(column_number), row + 1));
                    }
                    match format {
                        Some(format) => sheet.write_string_with_format(row_number, column_number, text, format),
                        None => sheet.write_string(row_number, column_number, text),
                    }
                }
            };
            wrote.map(|_| ()).map_err(|error| format!("{}: {error}", at()))?;
        }
    }
    if spec.rows.len() > 1 {
        sheet
            .set_freeze_panes(1, 0)
            .map_err(|error| format!("`{}`: {error}", spec.name))?;
    }
    sheet.set_autofit_max_width(60);
    sheet.autofit();
    Ok(Filled {
        formulas,
        unvalued,
        problems,
        text_numbers,
    })
}

fn write_formula<'a>(
    sheet: &'a mut Worksheet,
    row: u32,
    column: u16,
    formula: Formula,
    format: Option<&Format>,
) -> Result<&'a mut Worksheet, rust_xlsxwriter::XlsxError> {
    match format {
        Some(format) => sheet.write_formula_with_format(row, column, formula, format),
        None => sheet.write_formula(row, column, formula),
    }
}

/// `A2:A7` (or `A2`) as 0-based first row and column, last row and column.
fn range(text: &str) -> Result<(u32, u16, u32, u16), String> {
    let (first, last) = text.split_once(':').unwrap_or((text, text));
    let (first_row, first_column) = cell_ref(first).ok_or_else(|| format!("`{text}` is not a range such as A2:A7"))?;
    let (last_row, last_column) = cell_ref(last).ok_or_else(|| format!("`{text}` is not a range such as A2:A7"))?;
    Ok((first_row, first_column, last_row, last_column))
}

fn insert_chart(sheet: &mut Worksheet, name: &str, spec: &ChartSpec) -> Result<(), String> {
    let kind = chart_type(&spec.kind)?;
    if spec.series.is_empty() {
        return Err(format!("a chart of `{name}` has no series"));
    }
    let mut chart = Chart::new(kind);
    let (c_row1, c_col1, c_row2, c_col2) = range(&spec.categories)?;
    for series in &spec.series {
        let (v_row1, v_col1, v_row2, v_col2) = range(&series.values)?;
        let drawn = chart.add_series();
        drawn
            .set_categories((name, c_row1, c_col1, c_row2, c_col2))
            .set_values((name, v_row1, v_col1, v_row2, v_col2));
        if let Some(label) = &series.name {
            drawn.set_name(label.as_str());
        }
    }
    if let Some(title) = &spec.title {
        chart.title().set_name(title.as_str());
    }
    if let Some(title) = &spec.x_axis_title {
        chart.x_axis().set_name(title.as_str());
    }
    if let Some(title) = &spec.y_axis_title {
        chart.y_axis().set_name(title.as_str());
    }
    chart.set_width(480);
    chart.set_height(288);
    let (row, column) = cell_ref(&spec.at).ok_or_else(|| format!("`{}` is not a cell such as H2", spec.at))?;
    sheet
        .insert_chart(row, column, &chart)
        .map_err(|error| format!("a chart of `{name}`: {error}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{SheetSpec, build};

    fn sheet(json: serde_json::Value) -> SheetSpec {
        serde_json::from_value(json).unwrap()
    }

    #[test]
    fn a_workbook_with_formulas_and_a_chart_is_built() {
        let plan = sheet(serde_json::json!({
            "name": "Plan",
            "rows": [
                ["Year", "Capital", "Rent"],
                [2026, 1000, "=B2*0.08"],
                [2027, "=B2+C2", null],
                ["Total", "=SUM(B2:B3)", true]
            ],
            "number_formats": {"B": "#,##0", "C": "0.0%"},

            "charts": [{"kind": "column", "title": "Capital", "categories": "A2:A3",
                        "series": [{"name": "Capital", "values": "B2:B3"}], "at": "F2"}]
        }));
        let (bytes, summary, _notes) = build(&[plan]).unwrap();
        assert!(bytes.starts_with(b"PK"));
        assert!(
            summary.contains("1 sheets") && summary.contains("3 formulas") && summary.contains("1 charts"),
            "{summary}"
        );
    }

    #[test]
    fn a_text_that_looks_like_a_number_and_unvalued_formulas_are_noted() {
        let plan = sheet(serde_json::json!({
            "name": "Plan",
            "rows": [["Capital", "Gain"], ["1,000,000", "=A2*0.08"], ["8 %", "=A3*2"], ["Total", null]]
        }));
        let (_bytes, _summary, notes) = build(&[plan]).unwrap();
        assert_eq!(notes.len(), 2, "{notes:?}");
        assert!(notes[0].contains("A2, A3") && notes[0].contains("#VALUE!"), "{notes:?}");
        // `1,000,000` is not a number to the engine either: the formula over it is told as an error.
        assert!(notes[1].contains("B2 `=A2*0.08` gives #VALUE!"), "{notes:?}");
    }

    #[test]
    fn numbers_written_as_text_are_told_from_words() {
        assert!(super::looks_numeric("1,000,000") && super::looks_numeric("8%") && super::looks_numeric("-3.5"));
        assert!(super::looks_numeric("1 000 000") && super::looks_numeric("12\u{a0}500"));
        assert!(
            !super::looks_numeric("Year 2026")
                && !super::looks_numeric("A1")
                && !super::looks_numeric("")
                && !super::looks_numeric("%")
        );
    }

    #[test]
    fn mistakes_are_named() {
        assert!(build(&[]).unwrap_err().contains("at least one sheet"));
        let bad_name = sheet(serde_json::json!({"name": "a/b", "rows": [["x"]]}));
        assert!(build(&[bad_name]).unwrap_err().contains("sheet name"));
        let bad_chart = sheet(serde_json::json!({"name": "S", "rows": [["x"]],
            "charts": [{"kind": "line", "categories": "A1:A", "series": [{"values": "B1:B2"}], "at": "D1"}]}));
        assert!(build(&[bad_chart]).unwrap_err().contains("not a range"));
        let bad_column = sheet(serde_json::json!({"name": "S", "rows": [["x"]], "number_formats": {"1": "0"}}));
        assert!(build(&[bad_column]).unwrap_err().contains("not a column"));
    }
}
