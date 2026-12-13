//! What the agent receives before the first message (14.30): the system prompt and the tools, with everything that can be
//! switched on switched on. Writes files into the folder named by `SESHAT_PROMPT_DIR` and does nothing without it; run it
//! with `cargo xtask prompt`.
// Test code: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fmt::Write as _;
use std::sync::Arc;

use seshat_host::{Host, PermissionMode, TurnRequest};
use seshat_model_api::{ScriptedModel, Turn};

/// One turn of `project` (or none) in `mode`: the system prompt, and the name, description and schema of each tool.
async fn first_request(
    host: &Host,
    project: Option<&str>,
    mode: PermissionMode,
) -> (String, Vec<(String, String, String)>) {
    let model = Arc::new(ScriptedModel::new(vec![Turn::text("ok")]));
    let mut request = TurnRequest::new("hello")
        .with_mode(mode)
        .with_model(Arc::clone(&model) as _);
    if let Some(project) = project {
        request = request.in_project(project.to_owned());
    }
    let mut handle = host.start_turn(request).await.unwrap();
    while handle.events.recv().await.is_some() {}
    let sent = &model.requests()[0];
    let tools = sent
        .tools
        .iter()
        .map(|tool| {
            (
                tool.name.clone(),
                tool.description.clone(),
                tool.input_schema.to_string(),
            )
        })
        .collect();
    (sent.system.clone().unwrap_or_default(), tools)
}

#[tokio::test]
async fn the_prompt_and_the_tools_are_written_down_when_asked() {
    let Some(out) = std::env::var_os("SESHAT_PROMPT_DIR") else {
        return;
    };
    let out = std::path::PathBuf::from(out);
    std::fs::create_dir_all(&out).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let host = Host::open(dir.path().join("data")).unwrap();
    let folder = dir.path().join("work");
    std::fs::create_dir(&folder).unwrap();
    let project = host.projects().add("work", &folder).unwrap().id;
    host.boards()
        .set_brief(
            &project,
            "A tool to follow orders and invoices for small shops.",
            seshat_host::Mover::Person,
        )
        .unwrap();

    let all_on = serde_json::json!({"rich_answers_enabled": true, "natural_writing_enabled": true});
    let rich_off = serde_json::json!({"rich_answers_enabled": false, "natural_writing_enabled": false});
    let mut table = String::from("scenario\tsystem_chars\ttools\ttool_chars\n");
    for (name, prefs, project, mode) in [
        ("all-on-home", &all_on, None, PermissionMode::Ask),
        ("all-on-project", &all_on, Some(project.as_str()), PermissionMode::Ask),
        (
            "all-on-project-read-only",
            &all_on,
            Some(project.as_str()),
            PermissionMode::ReadOnly,
        ),
        ("minimal-home", &rich_off, None, PermissionMode::Ask),
    ] {
        host.settings().set("preferences", prefs).unwrap();
        let (system, tools) = first_request(&host, project, mode).await;
        let mut text = format!("# System prompt\n\n{system}\n\n# Tools\n");
        let mut tool_chars = 0;
        for (tool, description, schema) in &tools {
            tool_chars += description.len() + schema.len();
            write!(text, "\n## {tool}\n\n{description}\n\n```json\n{schema}\n```\n").unwrap();
        }
        std::fs::write(out.join(format!("{name}.md")), text).unwrap();
        writeln!(table, "{name}\t{}\t{}\t{tool_chars}", system.len(), tools.len()).unwrap();
    }
    std::fs::write(out.join("sizes.tsv"), table).unwrap();
}
