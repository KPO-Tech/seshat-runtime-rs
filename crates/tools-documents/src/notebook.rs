//! `notebook_write` and `notebook_edit`: Jupyter notebooks (`.ipynb`, nbformat 4). Reading one is `read_file`, which shows its cells and
//! outputs. Running the cells needs a Jupyter kernel, which this crate does not start.

use std::time::{SystemTime, UNIX_EPOCH};

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::save;
use seshat_agent_tools::{ToolContext, ToolOutput, TypedTool};
use seshat_tools_files::fs::FileStates;
use seshat_tools_files::paths::{Target, blocking, resolve};

/// The most cells in a notebook one call writes.
const MAX_CELLS: usize = 5_000;
/// The most bytes of a notebook that an edit reads.
const MAX_BYTES: u64 = 32 * 1024 * 1024;

// The doc comments of these types are the schema the model reads, on every request where the tool is shown: kept short.

/// A cell to write.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CellSpec {
    /// `code` (default) or `markdown`.
    #[serde(default)]
    pub cell_type: Option<String>,
    /// The text of the cell.
    pub source: String,
}

/// Arguments of `notebook_write`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NotebookWriteArgs {
    /// Path of the `.ipynb` file (replaced if there).
    pub path: String,
    /// The cells, in order.
    pub cells: Vec<CellSpec>,
    /// Jupyter kernel name (default `python3`).
    #[serde(default)]
    pub kernel: Option<String>,
    /// Language (default `python`).
    #[serde(default)]
    pub language: Option<String>,
}

/// Writes a whole notebook.
#[derive(Clone, Debug, Default)]
pub struct NotebookWrite {
    states: FileStates,
}

impl NotebookWrite {
    /// The tool, sharing `states` with the other file tools.
    #[must_use]
    pub fn with_states(states: FileStates) -> Self {
        Self { states }
    }
}

impl TypedTool for NotebookWrite {
    type Args = NotebookWriteArgs;

    fn name(&self) -> &'static str {
        "notebook_write"
    }

    fn description(&self) -> &'static str {
        "Create a Jupyter notebook (.ipynb) from cells, or replace one whole. To change cells of an existing notebook use notebook_edit; to read one, read_file. Cells are not run."
    }

    async fn run(&self, args: NotebookWriteArgs, ctx: &ToolContext) -> ToolOutput {
        let root = ctx.working_dir.clone();
        let states = self.states.clone();
        let path = args.path.clone();
        let written = blocking(move || {
            let target = match resolve(&root, &args.path) {
                Ok(target) => target,
                Err(message) => return ToolOutput::error(message),
            };
            if args.cells.len() > MAX_CELLS {
                return ToolOutput::error(format!("{} cells: at most {MAX_CELLS}", args.cells.len()));
            }
            let mut cells = Vec::with_capacity(args.cells.len());
            for (index, spec) in args.cells.iter().enumerate() {
                match new_cell(spec.cell_type.as_deref(), &spec.source, index) {
                    Ok(cell) => cells.push(cell),
                    Err(message) => return ToolOutput::error(format!("cells[{index}]: {message}")),
                }
            }
            let kernel = args.kernel.as_deref().unwrap_or("python3");
            let language = args.language.as_deref().unwrap_or("python");
            let notebook = json!({
                "cells": cells,
                "metadata": {
                    "kernelspec": {"display_name": kernel, "language": language, "name": kernel},
                    "language_info": {"name": language},
                },
                "nbformat": 4,
                "nbformat_minor": 5,
            });
            save_notebook(&target, &notebook, &states, &format!("{} cells", args.cells.len()))
        })
        .await;
        self.states
            .after_write(ctx.working_dir.clone(), vec![path], written)
            .await
    }
}

/// One change to a notebook's cells.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CellEdit {
    /// `replace` (default), `insert` or `delete`.
    #[serde(default)]
    pub mode: Option<String>,
    /// The cell: its id, or its 0-based place as `cell-2`. `insert` puts the new cell before it, and at the end when this is left out.
    #[serde(default)]
    pub cell: Option<String>,
    /// The new text (`replace`, `insert`).
    #[serde(default)]
    pub source: Option<String>,
    /// `code` or `markdown`: for `insert` (default `code`); for `replace`, to change the kind.
    #[serde(default)]
    pub cell_type: Option<String>,
}

/// Arguments of `notebook_edit`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NotebookEditArgs {
    /// Path of the `.ipynb` file.
    pub path: String,
    /// The changes, made in order (a cell named after an insert counts the cells as they are by then).
    pub edits: Vec<CellEdit>,
}

/// Changes cells of a notebook.
#[derive(Clone, Debug, Default)]
pub struct NotebookEdit {
    states: FileStates,
}

impl NotebookEdit {
    /// The tool, sharing `states` with the other file tools.
    #[must_use]
    pub fn with_states(states: FileStates) -> Self {
        Self { states }
    }
}

impl TypedTool for NotebookEdit {
    type Args = NotebookEditArgs;

    fn name(&self) -> &'static str {
        "notebook_edit"
    }

    fn description(&self) -> &'static str {
        "Change cells of a Jupyter notebook (.ipynb): replace, insert or delete, several in one call. The other cells, their outputs and the metadata stay as they are; a replaced code cell loses its old output. Read the notebook first (read_file) to see the cell ids."
    }

    async fn run(&self, args: NotebookEditArgs, ctx: &ToolContext) -> ToolOutput {
        let root = ctx.working_dir.clone();
        let states = self.states.clone();
        let path = args.path.clone();
        let written = blocking(move || {
            let target = match resolve(&root, &args.path) {
                Ok(target) => target,
                Err(message) => return ToolOutput::error(message),
            };
            let mut notebook = match load(&target) {
                Ok(notebook) => notebook,
                Err(message) => return ToolOutput::error(message),
            };
            if args.edits.is_empty() {
                return ToolOutput::error("`edits` is empty: nothing to change");
            }
            let Some(cells) = notebook.get_mut("cells").and_then(Value::as_array_mut) else {
                return ToolOutput::error("that file has no `cells` list: it is not a notebook");
            };
            let mut notes = Vec::new();
            for (number, edit) in args.edits.iter().enumerate() {
                match apply(cells, edit) {
                    Ok(note) => notes.push(note),
                    Err(message) => {
                        return ToolOutput::error(format!("edits[{number}]: {message} (nothing was written)"));
                    }
                }
            }
            let count = cells.len();
            save_notebook(
                &target,
                &notebook,
                &states,
                &format!("{count} cells; {}", notes.join(", ")),
            )
        })
        .await;
        self.states
            .after_write(ctx.working_dir.clone(), vec![path], written)
            .await
    }
}

fn save_notebook(target: &Target, notebook: &Value, states: &FileStates, what: &str) -> ToolOutput {
    match serde_json::to_vec_pretty(notebook) {
        Ok(mut bytes) => {
            bytes.push(b'\n');
            save(target, &bytes, states, what)
        }
        Err(error) => ToolOutput::error(format!("the notebook could not be written: {error}")),
    }
}

fn load(target: &Target) -> Result<Value, String> {
    let shown = target.shown();
    let meta = std::fs::metadata(&target.path)
        .map_err(|_| format!("`{shown}` does not exist: write it with notebook_write"))?;
    if meta.len() > MAX_BYTES {
        return Err(format!("`{shown}` is {} bytes: too big to edit", meta.len()));
    }
    let bytes = std::fs::read(&target.path).map_err(|error| format!("`{shown}` could not be read: {error}"))?;
    let notebook: Value =
        serde_json::from_slice(&bytes).map_err(|_| format!("`{shown}` is not a notebook (the JSON cannot be read)"))?;
    if notebook
        .get("nbformat")
        .and_then(Value::as_u64)
        .is_none_or(|format| format < 4)
    {
        return Err(format!("`{shown}` is not a notebook of format 4"));
    }
    Ok(notebook)
}

/// A new cell (`code` by default). The id is made of the time and the place, which no other cell of the notebook shares.
fn new_cell(kind: Option<&str>, source: &str, index: usize) -> Result<Value, String> {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let id = format!("c{nanos:x}-{index}");
    match kind.map_or("code", str::trim) {
        "code" => Ok(
            json!({"cell_type": "code", "id": id, "metadata": {}, "source": lines(source), "outputs": [], "execution_count": null}),
        ),
        "markdown" => Ok(json!({"cell_type": "markdown", "id": id, "metadata": {}, "source": lines(source)})),
        other => Err(format!("cell_type `{other}`: use code or markdown")),
    }
}

/// A text as the list of lines nbformat keeps (each but the last ends with its line break).
fn lines(text: &str) -> Vec<String> {
    text.split_inclusive('\n').map(str::to_owned).collect()
}

/// The place of the cell `named` in `cells`: by id, or `cell-N`.
fn find(cells: &[Value], named: &str) -> Result<usize, String> {
    let named = named.trim();
    if let Some(at) = cells
        .iter()
        .position(|cell| cell.get("id").and_then(Value::as_str) == Some(named))
    {
        return Ok(at);
    }
    if let Some(number) = named.strip_prefix("cell-").and_then(|n| n.parse::<usize>().ok()) {
        return if number < cells.len() {
            Ok(number)
        } else {
            Err(format!("there is no cell {number} (the notebook has {})", cells.len()))
        };
    }
    Err(format!(
        "there is no cell `{named}`: give its id, or `cell-N` for its place"
    ))
}

fn apply(cells: &mut Vec<Value>, edit: &CellEdit) -> Result<String, String> {
    match edit.mode.as_deref().map_or("replace", str::trim) {
        "replace" => {
            let at = find(cells, edit.cell.as_deref().ok_or("`replace` needs `cell`")?)?;
            let source = edit.source.as_deref().ok_or("`replace` needs `source`")?;
            let current = cells[at]
                .get("cell_type")
                .and_then(Value::as_str)
                .unwrap_or("code")
                .to_owned();
            let kind = edit.cell_type.as_deref().unwrap_or(&current);
            let mut fresh = new_cell(Some(kind), source, at)?;
            // The cell keeps its id and its metadata; a code cell's old output no longer belongs to the new text, so it goes.
            if let (Some(old), Some(new)) = (cells[at].as_object(), fresh.as_object_mut()) {
                keep(old, new, &["id", "metadata"]);
            }
            cells[at] = fresh;
            Ok(format!("replaced cell {at}"))
        }
        "insert" => {
            let at = match edit.cell.as_deref() {
                Some(named) => find(cells, named)?,
                None => cells.len(),
            };
            let source = edit.source.as_deref().ok_or("`insert` needs `source`")?;
            cells.insert(at, new_cell(edit.cell_type.as_deref(), source, at)?);
            Ok(format!("inserted at {at}"))
        }
        "delete" => {
            let at = find(cells, edit.cell.as_deref().ok_or("`delete` needs `cell`")?)?;
            cells.remove(at);
            Ok(format!("deleted cell {at}"))
        }
        other => Err(format!("mode `{other}`: use replace, insert or delete")),
    }
}

fn keep(old: &Map<String, Value>, new: &mut Map<String, Value>, keys: &[&str]) {
    for key in keys {
        if let Some(value) = old.get(*key) {
            new.insert((*key).to_owned(), value.clone());
        }
    }
}
