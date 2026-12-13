//! `write_xlsx` and `write_docx` through the registry, read back with `read_file`.

// Test code: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use serde_json::{Value, json};
use seshat_agent_tools::{CancellationToken, ToolContext, ToolOutput, ToolRegistry};
use seshat_tools_files::fs::{self, FileStates};
use tempfile::TempDir;

struct Workspace {
    dir: TempDir,
    registry: ToolRegistry,
}

impl Workspace {
    fn new() -> Self {
        let mut registry = ToolRegistry::new();
        let states = FileStates::default();
        fs::register_all_with(&mut registry, &states).unwrap();
        seshat_tools_documents::register_documents(&mut registry, &states).unwrap();
        Self {
            dir: tempfile::tempdir().unwrap(),
            registry,
        }
    }

    async fn call(&self, tool: &str, input: Value) -> ToolOutput {
        let ctx = ToolContext::new(self.dir.path(), CancellationToken::new());
        self.registry.call(tool, input, &ctx).await
    }
}

#[tokio::test]
async fn a_workbook_is_written_and_read_back_with_its_formulas() {
    let ws = Workspace::new();
    let made = ws
        .call(
            "write_xlsx",
            json!({
                "path": "study/plan.xlsx",
                "sheets": [{
                    "name": "Capital",
                    "rows": [["Capital", "Rate", "Gain"], [1_000_000, 0.08, "=A2*B2"]],
                    "number_formats": {"A": "#,##0", "B": "0%"},
                    "charts": [{"kind": "column", "categories": "A2:A2", "series": [{"values": "C2:C2"}], "at": "E2"}]
                }]
            }),
        )
        .await;
    assert!(!made.is_error, "{}", made.text_content());
    assert!(
        made.text_content().contains("created `study/plan.xlsx`"),
        "{}",
        made.text_content()
    );
    let read = ws.call("read_file", json!({"path": "study/plan.xlsx"})).await;
    let text = read.text_content();
    assert!(!read.is_error, "{text}");
    assert!(text.contains("## Sheet: Capital"), "{text}");
    assert!(text.contains("| 2 | 1000000 | 0.08 | 80000 [=A2*B2] |"), "{text}");
}

#[tokio::test]
async fn a_document_is_written_replaced_and_kept_inside_the_working_directory() {
    let ws = Workspace::new();
    let made = ws
        .call(
            "write_docx",
            json!({"path": "report.docx", "title": "Study", "markdown": "## Findings\n\nBenin leads.\n"}),
        )
        .await;
    assert!(!made.is_error, "{}", made.text_content());
    let again = ws
        .call(
            "write_docx",
            json!({"path": "report.docx", "markdown": "Second version"}),
        )
        .await;
    assert!(
        again.text_content().contains("replaced `report.docx`"),
        "{}",
        again.text_content()
    );
    let text = ws
        .call("read_file", json!({"path": "report.docx"}))
        .await
        .text_content();
    assert!(text.contains("Second version") && !text.contains("Benin"), "{text}");
    let outside = ws
        .call("write_docx", json!({"path": "../escape.docx", "markdown": "x"}))
        .await;
    assert!(outside.is_error, "{}", outside.text_content());
    assert!(!ws.dir.path().parent().unwrap().join("escape.docx").exists());
}

#[tokio::test]
async fn a_bad_description_is_refused_with_the_reason() {
    let ws = Workspace::new();
    let none = ws.call("write_xlsx", json!({"path": "a.xlsx", "sheets": []})).await;
    assert!(
        none.is_error && none.text_content().contains("at least one sheet"),
        "{}",
        none.text_content()
    );
    let unknown = ws
        .call(
            "write_xlsx",
            json!({"path": "a.xlsx", "sheets": [{"name": "S", "rows": [], "colour": "red"}]}),
        )
        .await;
    assert!(unknown.is_error, "{}", unknown.text_content());
    assert!(!ws.dir.path().join("a.xlsx").exists());
}

/// What each tool's description and schema cost on every request: kept small on purpose.
#[test]
fn the_document_tools_stay_small_in_the_request() {
    let ws = Workspace::new();
    for (name, most) in [
        // 3,000 since `update` and `remove_sheets` (18.17): the tool is deferred, so it costs only once loaded.
        ("write_xlsx", 3_000),
        ("write_docx", 1_500),
        ("present_artifact", 1_100),
        ("notebook_write", 1_200),
        ("notebook_edit", 1_700),
    ] {
        let spec = ws.registry.specs().iter().find(|spec| spec.name == name).unwrap();
        let size = serde_json::to_string(spec).unwrap().len();
        assert!(
            size <= most,
            "{name} is {size} characters in the request: at most {most}"
        );
    }
}

#[tokio::test]
async fn formulas_carry_their_computed_values_and_errors_are_told() {
    let ws = Workspace::new();
    let made = ws
        .call(
            "write_xlsx",
            json!({
                "path": "loan.xlsx",
                "sheets": [
                    {"name": "Inputs", "rows": [["Name", "Value"], ["Capital", 5_000_000], ["Rate", 0.08], ["Years", 10]]},
                    {"name": "Loan", "rows": [
                        ["Payment", "Total", "Gain", "Broken", "Unknown"],
                        ["=-PMT(Inputs!B3/12, Inputs!B4*12, Inputs!B2)", "=A2*Inputs!B4*12", "=B2-Inputs!B2", "=Inputs!B2/0", "=XIRRX(1)"]
                    ]}
                ]
            }),
        )
        .await;
    let said = made.text_content();
    assert!(!made.is_error, "{said}");
    assert!(
        said.contains("warning: formulas that give an error")
            && said.contains("`Loan` D2 `=Inputs!B2/0` gives #DIV/0!"),
        "{said}"
    );
    assert!(
        said.contains("1 formulas use a function or a name this tool cannot compute (=XIRRX(1))"),
        "{said}"
    );
    let read = ws.call("read_file", json!({"path": "loan.xlsx"})).await.text_content();
    assert!(
        read.contains("60663.7971776789 [=-PMT(Inputs!B3/12, Inputs!B4*12, Inputs!B2)]"),
        "{read}"
    );
    assert!(read.contains("7279655.66132147"), "{read}");
    assert!(
        read.contains("#DIV/0! [=Inputs!B2/0]") && read.contains("#NAME? [=XIRRX(1)]"),
        "{read}"
    );
}

#[tokio::test]
async fn the_calculate_tool_is_registered_and_answers() {
    let mut registry = ToolRegistry::new();
    seshat_tools_calc::register(&mut registry).unwrap();
    let ctx = ToolContext::new(std::env::temp_dir(), CancellationToken::new());
    let out = registry
        .call(
            "calculate",
            json!({"expressions": ["=IRR(-1000, 300, 400, 500)"]}),
            &ctx,
        )
        .await;
    assert!(!out.is_error, "{}", out.text_content());
    assert!(
        out.text_content().contains("= 0.0889633946933"),
        "{}",
        out.text_content()
    );
}

#[tokio::test]
async fn a_made_file_is_presented_to_the_person() {
    let ws = Workspace::new();
    ws.call("write_docx", json!({"path": "out/report.docx", "markdown": "Hello"}))
        .await;
    let shown = ws
        .call(
            "present_artifact",
            json!({"path": "out/report.docx", "title": "The report"}),
        )
        .await;
    assert!(!shown.is_error, "{}", shown.text_content());
    let payload: Value = serde_json::from_str(&shown.text_content()).unwrap();
    assert_eq!(payload["path"], "out/report.docx");
    assert_eq!(payload["kind"], "docx");
    assert_eq!(payload["title"], "The report");
    let escape = ws.call("present_artifact", json!({"path": "../secret.pdf"})).await;
    assert!(escape.is_error, "{}", escape.text_content());
}

#[tokio::test]
async fn a_long_report_is_written_in_parts_and_made_a_document_from_its_file() {
    let ws = Workspace::new();
    for part in [
        "# Market study\n\nBenin leads the region.\n",
        "\n## Risks\n\nTitle fraud is frequent.\n",
    ] {
        let wrote = ws
            .call(
                "write_file",
                json!({"path": "report.md", "content": part, "append": true}),
            )
            .await;
        assert!(!wrote.is_error, "{}", wrote.text_content());
    }
    let made = ws
        .call(
            "write_docx",
            json!({"path": "report.docx", "markdown_path": "report.md", "title": "Study"}),
        )
        .await;
    assert!(!made.is_error, "{}", made.text_content());
    let text = ws
        .call("read_file", json!({"path": "report.docx"}))
        .await
        .text_content();
    assert!(text.contains("Benin leads") && text.contains("Title fraud"), "{text}");
    // One source only, and a source that exists.
    let both = ws
        .call(
            "write_docx",
            json!({"path": "x.docx", "markdown": "a", "markdown_path": "report.md"}),
        )
        .await;
    assert!(
        both.is_error && both.text_content().contains("not both"),
        "{}",
        both.text_content()
    );
    let neither = ws.call("write_docx", json!({"path": "x.docx"})).await;
    assert!(
        neither.is_error && neither.text_content().contains("markdown_path"),
        "{}",
        neither.text_content()
    );
    let missing = ws
        .call("write_docx", json!({"path": "x.docx", "markdown_path": "nope.md"}))
        .await;
    assert!(missing.is_error, "{}", missing.text_content());
    let outside = ws
        .call("write_docx", json!({"path": "x.docx", "markdown_path": "../report.md"}))
        .await;
    assert!(outside.is_error, "{}", outside.text_content());
}

#[tokio::test]
async fn a_workbook_is_changed_by_sending_only_the_sheets_that_change() {
    let ws = Workspace::new();
    let made = ws
        .call(
            "write_xlsx",
            json!({"path": "study/sim.xlsx", "sheets": [
                {"name": "Inputs", "rows": [["Capital", "Rate"], [1_000_000, 0.08]]},
                {"name": "Result", "rows": [["Gain"], ["=Inputs!A2*Inputs!B2"]]},
                {"name": "Notes", "rows": [["First draft"]]}
            ]}),
        )
        .await;
    assert!(!made.is_error, "{}", made.text_content());

    // One sheet changes (the input), one is added with a chart, one goes: the others stay as they were.
    let changed = ws
        .call(
            "write_xlsx",
            json!({"path": "study/sim.xlsx", "update": true, "remove_sheets": ["notes"], "sheets": [
                {"name": "Inputs", "rows": [["Capital", "Rate"], [2_000_000, 0.1]]},
                {"name": "Chart data", "rows": [["Year", "Value"], [1, 10], [2, 20]],
                 "charts": [{"kind": "line", "categories": "A2:A3", "series": [{"values": "B2:B3"}], "at": "D2"}]}
            ]}),
        )
        .await;
    assert!(!changed.is_error, "{}", changed.text_content());
    let text = changed.text_content();
    assert!(
        text.contains("1 sheets kept") && text.contains("3 sheets") && text.contains("1 charts"),
        "{text}"
    );
    let read = ws
        .call("read_file", json!({"path": "study/sim.xlsx"}))
        .await
        .text_content();
    assert!(
        read.contains("2000000") && !read.contains("1000000"),
        "the replaced sheet: {read}"
    );
    // The sheet that stayed is recomputed against the new inputs: 2,000,000 x 0.1.
    assert!(
        read.contains("200000") && read.contains("Chart data") && !read.contains("First draft"),
        "{read}"
    );

    // Refusals, each with its reason.
    let unknown = ws
        .call(
            "write_xlsx",
            json!({"path": "study/other.xlsx", "update": true, "sheets": [{"name": "A", "rows": [["x"]]}]}),
        )
        .await;
    assert!(
        unknown.is_error && unknown.text_content().contains("write it whole"),
        "{}",
        unknown.text_content()
    );
    let nothing = ws
        .call("write_xlsx", json!({"path": "study/sim.xlsx", "update": true}))
        .await;
    assert!(
        nothing.is_error && nothing.text_content().contains("changes nothing"),
        "{}",
        nothing.text_content()
    );
    let ghost = ws
        .call(
            "write_xlsx",
            json!({"path": "study/sim.xlsx", "update": true, "remove_sheets": ["Nope"]}),
        )
        .await;
    assert!(
        ghost.is_error && ghost.text_content().contains("no sheet `Nope`"),
        "{}",
        ghost.text_content()
    );
    let stray = ws
        .call(
            "write_xlsx",
            json!({"path": "x.xlsx", "remove_sheets": ["A"], "sheets": [{"name": "A", "rows": [["x"]]}]}),
        )
        .await;
    assert!(
        stray.is_error && stray.text_content().contains("goes with `update"),
        "{}",
        stray.text_content()
    );

    // A workbook changed by someone since this tool wrote it is not rebuilt from the old description: that would undo the change.
    let file = ws.dir.path().join("study/sim.xlsx");
    let mut bytes = std::fs::read(&file).unwrap();
    bytes.push(0);
    std::fs::write(&file, bytes).unwrap();
    let stale = ws
        .call(
            "write_xlsx",
            json!({"path": "study/sim.xlsx", "update": true, "sheets": [{"name": "Inputs", "rows": [["x"]]}]}),
        )
        .await;
    assert!(
        stale.is_error && stale.text_content().contains("was changed since"),
        "{}",
        stale.text_content()
    );
}

#[tokio::test]
async fn a_notebook_is_written_and_its_cells_are_changed_in_place() {
    let ws = Workspace::new();
    let made = ws
        .call(
            "notebook_write",
            json!({"path": "work/study.ipynb", "cells": [
                {"cell_type": "markdown", "source": "# Study
            The data."},
                {"source": "import math
            print(math.pi)"},
                {"source": "x = 1"}
            ]}),
        )
        .await;
    assert!(!made.is_error, "{}", made.text_content());
    let read = ws
        .call("read_file", json!({"path": "work/study.ipynb"}))
        .await
        .text_content();
    assert!(
        read.contains("# Study") && read.contains("math.pi") && read.contains("x = 1"),
        "{read}"
    );

    // A cell that was run keeps its output when another cell changes; the cell that changes loses its own.
    let file = ws.dir.path().join("work/study.ipynb");
    let mut notebook: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    notebook["cells"][1]["outputs"] = json!([{"output_type": "stream", "name": "stdout", "text": ["3.14159
"]}]);
    notebook["cells"][2]["outputs"] = json!([{"output_type": "stream", "name": "stdout", "text": ["old
"]}]);
    std::fs::write(&file, serde_json::to_vec(&notebook).unwrap()).unwrap();

    let changed = ws
        .call(
            "notebook_edit",
            json!({"path": "work/study.ipynb", "edits": [
                {"cell": "cell-2", "source": "x = 2"},
                {"mode": "insert", "cell": "cell-1", "cell_type": "markdown", "source": "Now the number."},
                {"mode": "delete", "cell": "cell-0"}
            ]}),
        )
        .await;
    assert!(!changed.is_error, "{}", changed.text_content());
    let after: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    let cells = after["cells"].as_array().unwrap();
    // The heading went, the note came before the first code cell, then the pi cell, then the changed one.
    assert_eq!(cells.len(), 3);
    assert_eq!(cells[0]["source"], json!(["Now the number."]));
    assert_eq!(
        cells[1]["outputs"][0]["text"],
        json!(["3.14159
"]),
        "an untouched cell keeps its output"
    );
    assert_eq!(cells[2]["source"], json!(["x = 2"]));
    assert_eq!(cells[2]["outputs"], json!([]), "the replaced cell lost its old output");
    assert_eq!(after["nbformat"], 4);

    // Refusals say why, and write nothing.
    let before = std::fs::read(&file).unwrap();
    for (input, expect) in [
        (
            json!({"path": "work/study.ipynb", "edits": [{"cell": "cell-9", "source": "x"}]}),
            "no cell 9",
        ),
        (
            json!({"path": "work/study.ipynb", "edits": [{"mode": "move", "cell": "cell-0"}]}),
            "use replace, insert or delete",
        ),
        (
            json!({"path": "work/study.ipynb", "edits": [{"cell": "cell-0"}]}),
            "needs `source`",
        ),
        (
            json!({"path": "work/nope.ipynb", "edits": [{"cell": "cell-0", "source": "x"}]}),
            "does not exist",
        ),
        (json!({"path": "work/study.ipynb", "edits": []}), "nothing to change"),
    ] {
        let refused = ws.call("notebook_edit", input).await;
        assert!(
            refused.is_error && refused.text_content().contains(expect),
            "{expect}: {}",
            refused.text_content()
        );
    }
    assert_eq!(
        std::fs::read(&file).unwrap(),
        before,
        "a refused edit leaves the file alone"
    );
    let not_notebook = ws
        .call("write_file", json!({"path": "plain.ipynb", "content": "{\"a\": 1}"}))
        .await;
    assert!(!not_notebook.is_error, "{}", not_notebook.text_content());
    let wrong = ws
        .call(
            "notebook_edit",
            json!({"path": "plain.ipynb", "edits": [{"cell": "cell-0", "source": "x"}]}),
        )
        .await;
    assert!(
        wrong.is_error && wrong.text_content().contains("not a notebook"),
        "{}",
        wrong.text_content()
    );
}
