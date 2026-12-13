//! A run keeps its checklist: the model creates a list in one call and moves it on, with no approver, and the host sees
//! every change.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use serde_json::json;
use seshat_agent_loop::permissions::Policy;
use seshat_agent_loop::{Agent, Stop};
use seshat_agent_tools::ToolRegistry;
use seshat_core_types::{Message, ToolResultContent};
use seshat_model_api::{CancellationToken, ScriptedModel, Turn};
use seshat_tools_work::tasks::{TaskEvent, TaskStatus, Tasks};

#[tokio::test]
async fn a_scripted_run_creates_a_list_moves_it_on_and_the_host_sees_each_change() {
    let board = Tasks::new();
    let mut events = board.subscribe();
    let mut tools = ToolRegistry::new();
    for tool in board.tools() {
        tools.register(tool).unwrap();
    }
    let agent = Agent::builder()
        .model(ScriptedModel::new([
            Turn::tool_call(
                "c1",
                "task_create",
                json!({"tasks": [
                    {"subject": "Read the code", "description": "Find the entry point"},
                    {"subject": "Fix the bug", "description": "In the parser"},
                    {"subject": "Run the tests", "description": "All of them"}
                ]}),
            ),
            Turn::tool_call(
                "c2",
                "task_update",
                json!({"updates": [{"taskId": "1", "status": "in_progress"}]}),
            ),
            Turn::tool_call(
                "c3",
                "task_update",
                json!({"updates": [{"taskId": "1", "status": "completed"}, {"taskId": "2", "status": "in_progress"}]}),
            ),
            Turn::tool_call("c4", "task_list", json!({"status": "running"})),
            Turn::text("Two steps to go."),
        ]))
        .tools(tools)
        // The default policy, no approver: a tool that needed approval would be denied.
        .permissions(Policy::default())
        .build()
        .unwrap();
    let outcome = agent
        .run(vec![Message::user("fix it")], CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(outcome.stop, Stop::Finished);
    assert_eq!(outcome.denials, 0, "the checklist needs no approval");

    let statuses: Vec<TaskStatus> = board.snapshot().iter().map(|t| t.status).collect();
    assert_eq!(
        statuses,
        [TaskStatus::Completed, TaskStatus::InProgress, TaskStatus::Pending]
    );

    let list = outcome
        .messages
        .iter()
        .flat_map(Message::tool_results)
        .last()
        .map(|result| {
            result
                .content
                .iter()
                .filter_map(|part| match part {
                    ToolResultContent::Text { text } => Some(text.as_str()),
                    _ => None,
                })
                .collect::<String>()
        })
        .unwrap();
    assert_eq!(
        list, "2 task(s):\n#2 [in_progress] Fix the bug\n#3 [pending] Run the tests",
        "what the model reads back"
    );

    let mut seen = Vec::new();
    while let Ok(event) = events.try_recv() {
        seen.push(match event {
            TaskEvent::Created(task) => format!("created {}", task.id),
            TaskEvent::Updated(task) => format!("{} {}", task.id, task.status.word()),
            TaskEvent::Deleted { id, .. } => format!("deleted {id}"),
            _ => "other".to_owned(),
        });
    }
    assert_eq!(
        seen,
        [
            "created 1",
            "created 2",
            "created 3",
            "1 in_progress",
            "1 completed",
            "2 in_progress"
        ],
        "the host followed the run from the first call to the last"
    );
}
