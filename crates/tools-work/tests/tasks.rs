//! The task list tools through the registry, as a model calls them.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value, json};
use seshat_agent_tools::{CancellationToken, ToolContext, ToolOutput, ToolRegistry};
use seshat_tools_work::tasks::{TaskEvent, TaskStatus, Tasks};

struct Run {
    board: Tasks,
    registry: ToolRegistry,
}

impl Run {
    fn new() -> Self {
        Self::with(Tasks::new())
    }

    fn with(board: Tasks) -> Self {
        let mut registry = ToolRegistry::new();
        for tool in board.tools() {
            registry.register(tool).unwrap();
        }
        Self { board, registry }
    }

    async fn call(&self, name: &str, input: Value) -> ToolOutput {
        self.registry
            .call(name, input, &ToolContext::new(".", CancellationToken::new()))
            .await
    }

    async fn ok(&self, name: &str, input: Value) -> String {
        let output = self.call(name, input).await;
        assert!(!output.is_error, "{name} failed: {}", output.text_content());
        output.text_content()
    }

    async fn err(&self, name: &str, input: Value) -> String {
        let output = self.call(name, input).await;
        assert!(output.is_error, "{name} should have failed: {}", output.text_content());
        output.text_content()
    }

    fn statuses(&self) -> Vec<(String, TaskStatus)> {
        self.board.snapshot().into_iter().map(|t| (t.id, t.status)).collect()
    }
}

fn three() -> Value {
    json!({"tasks": [
        {"subject": "Add the endpoint", "description": "A route for sessions", "activeForm": "Adding the endpoint"},
        {"subject": "Write the tests", "description": "Cover the route"},
        {"subject": "Update the docs", "description": "Document it", "metadata": {"area": "docs"}}
    ]})
}

#[tokio::test]
async fn the_tools_have_the_go_names_and_need_no_approval() {
    let run = Run::new();
    for name in ["task_create", "task_update", "task_get", "task_list", "task_stop"] {
        assert!(run.registry.get(name).is_some(), "{name}");
        assert!(
            run.registry.is_read_only(name),
            "{name} changes only the checklist: no approval"
        );
        assert!(!run.registry.delegates(name));
    }
    let create = run.registry.specs().iter().find(|s| s.name == "task_create").unwrap();
    let schema = create.input_schema.to_string();
    assert!(
        schema.contains("activeForm") && schema.contains("\"tasks\"") && schema.contains("metadata"),
        "{schema}"
    );
    let update = run.registry.specs().iter().find(|s| s.name == "task_update").unwrap();
    let schema = update.input_schema.to_string();
    assert!(
        schema.contains("addBlockedBy") && schema.contains("\"updates\"") && schema.contains("in_progress"),
        "{schema}"
    );
}

#[tokio::test]
async fn a_list_is_created_in_one_call_with_sequential_ids() {
    let run = Run::new();
    let text = run.ok("task_create", three()).await;
    assert_eq!(
        text,
        "Created task #1: Add the endpoint\nCreated task #2: Write the tests\nCreated task #3: Update the docs"
    );
    assert_eq!(
        run.statuses(),
        [
            ("1".into(), TaskStatus::Pending),
            ("2".into(), TaskStatus::Pending),
            ("3".into(), TaskStatus::Pending)
        ]
    );
    let single = run
        .ok(
            "task_create",
            json!({"subject": "One more", "description": "d", "activeForm": "Doing one more"}),
        )
        .await;
    assert_eq!(single, "Created task #4: One more");
    assert_eq!(run.board.get("3").unwrap().metadata["area"], "docs");
    assert_eq!(
        run.board.get("4").unwrap().active_form.as_deref(),
        Some("Doing one more")
    );
}

#[tokio::test]
async fn one_bad_item_creates_nothing() {
    let run = Run::new();
    let message = run
        .err(
            "task_create",
            json!({"tasks": [
                {"subject": "Good", "description": "d"},
                {"subject": "No description"}
            ]}),
        )
        .await;
    assert!(
        message.contains("tasks[1] needs a subject and a description"),
        "{message}"
    );
    assert!(run.board.snapshot().is_empty(), "all or none");
    run.err("task_create", json!({})).await;
    let first = run
        .ok("task_create", json!({"subject": "Ok", "description": "d"}))
        .await;
    assert!(first.contains("#1"), "a refused call does not use an id: {first}");
}

#[tokio::test]
async fn a_task_moves_through_its_statuses_and_two_updates_go_in_one_call() {
    let run = Run::new();
    run.ok("task_create", three()).await;
    let started = run
        .ok("task_update", json!({"taskId": "1", "status": "in_progress"}))
        .await;
    assert_eq!(started, "Updated task #1: status (pending -> in_progress)");
    let batch = run
        .ok(
            "task_update",
            json!({"updates": [{"taskId": "1", "status": "completed"}, {"taskId": "2", "status": "in_progress"}]}),
        )
        .await;
    assert_eq!(
        batch,
        "Updated task #1: status (in_progress -> completed)\nUpdated task #2: status (pending -> in_progress)"
    );
    assert_eq!(run.statuses()[0].1, TaskStatus::Completed);
    assert_eq!(run.statuses()[1].1, TaskStatus::InProgress);
    assert_eq!(
        run.ok("task_update", json!({"taskId": "1", "status": "completed"}))
            .await,
        "Task #1 unchanged"
    );
}

#[tokio::test]
async fn text_fields_and_metadata_are_updated_and_a_null_deletes_a_key() {
    let run = Run::new();
    run.ok("task_create", three()).await;
    let text = run
        .ok("task_update", json!({"taskId": "3", "subject": "Update the README", "owner": "Orion", "description": "Only the README", "activeForm": "Updating the README", "metadata": {"area": null, "size": "s"}}))
        .await;
    assert_eq!(
        text,
        "Updated task #3: subject, description, activeForm, owner, metadata"
    );
    let task = run.board.get("3").unwrap();
    assert_eq!(task.subject, "Update the README");
    assert_eq!(task.owner.as_deref(), Some("Orion"));
    assert_eq!(task.active_form.as_deref(), Some("Updating the README"));
    assert!(
        !task.metadata.contains_key("area") && task.metadata["size"] == "s",
        "{:?}",
        task.metadata
    );
}

#[tokio::test]
async fn links_are_kept_on_both_tasks_and_removed_with_a_deleted_task() {
    let run = Run::new();
    run.ok("task_create", three()).await;
    run.ok("task_update", json!({"taskId": "1", "addBlocks": ["2", "3"]}))
        .await;
    run.ok("task_update", json!({"taskId": "3", "addBlockedBy": ["2"]}))
        .await;
    assert_eq!(run.board.get("1").unwrap().blocks, ["2", "3"]);
    assert_eq!(run.board.get("2").unwrap().blocked_by, ["1"]);
    assert_eq!(run.board.get("2").unwrap().blocks, ["3"]);
    assert_eq!(run.board.get("3").unwrap().blocked_by, ["1", "2"]);
    run.ok("task_update", json!({"taskId": "1", "addBlocks": ["2"]})).await;
    assert_eq!(
        run.board.get("1").unwrap().blocks,
        ["2", "3"],
        "a link made twice is kept once"
    );
    let removed = run.ok("task_update", json!({"taskId": "2", "status": "deleted"})).await;
    assert_eq!(removed, "Updated task #2: deleted");
    assert!(run.board.get("2").is_none());
    assert_eq!(
        run.board.get("1").unwrap().blocks,
        ["3"],
        "the links to a removed task go with it"
    );
    assert_eq!(run.board.get("3").unwrap().blocked_by, ["1"]);
}

#[tokio::test]
async fn an_update_with_an_error_changes_nothing_and_a_batch_goes_on() {
    let run = Run::new();
    run.ok("task_create", three()).await;
    let bad = run
        .err(
            "task_update",
            json!({"taskId": "1", "status": "completed", "addBlocks": ["99"]}),
        )
        .await;
    assert!(bad.contains("task #99 does not exist"), "{bad}");
    assert_eq!(
        run.statuses()[0].1,
        TaskStatus::Pending,
        "the status was not applied either"
    );
    assert!(
        run.err("task_update", json!({"taskId": "1", "addBlocks": ["1"]}))
            .await
            .contains("itself")
    );
    assert!(
        run.err("task_update", json!({"taskId": "1", "status": "done"}))
            .await
            .contains("not a status")
    );
    assert!(
        run.err("task_update", json!({"taskId": "42", "status": "completed"}))
            .await
            .contains("task #42 does not exist")
    );
    assert!(
        run.err("task_update", json!({"status": "completed"}))
            .await
            .contains("taskId is required")
    );

    let batch = run
        .err("task_update", json!({"updates": [{"taskId": "42", "status": "completed"}, {"status": "completed"}, {"taskId": "2", "status": "in_progress"}]}))
        .await;
    assert!(batch.contains("Not updated: task #42 does not exist"), "{batch}");
    assert!(batch.contains("updates[1]: it needs a taskId"), "{batch}");
    assert!(
        batch.contains("Updated task #2: status (pending -> in_progress)"),
        "the item after the failures still ran: {batch}"
    );
    assert_eq!(run.statuses()[1].1, TaskStatus::InProgress);
}

#[tokio::test]
async fn a_task_is_read_listed_filtered_and_removed() {
    let run = Run::new();
    run.ok("task_create", three()).await;
    run.ok(
        "task_update",
        json!({"taskId": "1", "status": "completed", "owner": "Orion"}),
    )
    .await;
    run.ok(
        "task_update",
        json!({"taskId": "2", "status": "in_progress", "addBlockedBy": ["1"]}),
    )
    .await;

    let detail = run.ok("task_get", json!({"task_id": "3"})).await;
    assert_eq!(
        detail,
        "#3 Update the docs\nstatus: pending\ndescription: Document it\nmetadata: {\"area\":\"docs\"}"
    );
    let with_link = run.ok("task_get", json!({"task_id": "2"})).await;
    assert!(
        with_link.contains("status: in_progress") && with_link.contains("blocked by: #1"),
        "{with_link}"
    );
    run.err("task_get", json!({"task_id": "9"})).await;
    run.err("task_get", json!({})).await;

    let all = run.ok("task_list", json!({})).await;
    assert_eq!(
        all,
        "3 task(s):\n#1 [completed] Add the endpoint (Orion)\n#2 [in_progress] Write the tests - blocked by #1\n#3 [pending] Update the docs"
    );
    assert!(
        run.ok("task_list", json!({"status": "running"}))
            .await
            .starts_with("2 task(s):")
    );
    assert!(
        run.ok("task_list", json!({"status": "completed"}))
            .await
            .contains("#1 [completed]")
    );
    assert_eq!(
        run.ok("task_list", json!({"status": "pending"})).await,
        "1 task(s):\n#3 [pending] Update the docs"
    );
    run.err("task_list", json!({"status": "whenever"})).await;

    assert_eq!(
        run.ok("task_stop", json!({"task_id": "3"})).await,
        "Removed task #3: Update the docs"
    );
    run.err("task_stop", json!({"task_id": "3"})).await;
    assert_eq!(
        run.ok("task_list", json!({"status": "pending"})).await,
        "no task is pending"
    );
    let empty = Run::new();
    assert_eq!(empty.ok("task_list", json!({})).await, "the task list is empty");
}

#[tokio::test]
async fn the_host_follows_every_change_as_an_event() {
    let run = Run::new();
    let mut events = run.board.subscribe();
    run.ok(
        "task_create",
        json!({"tasks": [
            {"subject": "A", "description": "a"}, {"subject": "B", "description": "b"}
        ]}),
    )
    .await;
    run.ok(
        "task_update",
        json!({"taskId": "1", "status": "in_progress", "addBlocks": ["2"]}),
    )
    .await;
    run.ok("task_update", json!({"taskId": "1", "status": "deleted"})).await;
    let mut seen = Vec::new();
    while let Ok(event) = events.try_recv() {
        seen.push(match event {
            TaskEvent::Created(task) => format!("created {}", task.id),
            TaskEvent::Updated(task) => format!("updated {} {}", task.id, task.status.word()),
            TaskEvent::Deleted { id, .. } => format!("deleted {id}"),
            _ => "other".to_owned(),
        });
    }
    assert_eq!(
        seen,
        [
            "created 1",
            "created 2",
            "updated 1 in_progress",
            "updated 2 pending",
            "deleted 1",
            "updated 2 pending"
        ],
        "the task, then the one it was linked to; a removal then the neighbours it released"
    );
}

#[tokio::test]
async fn the_list_is_kept_with_the_session_and_its_json_is_the_frontends() {
    let run = Run::new();
    run.ok("task_create", three()).await;
    run.ok(
        "task_update",
        json!({"taskId": "1", "addBlocks": ["2"], "status": "completed"}),
    )
    .await;
    let snapshot = run.board.snapshot();
    let json = serde_json::to_value(&snapshot[1]).unwrap();
    assert_eq!(json["blockedBy"], json!(["1"]));
    assert!(json.get("createdAt").is_some() && json.get("updatedAt").is_some());
    assert_eq!(
        serde_json::to_value(&snapshot[0]).unwrap()["activeForm"],
        "Adding the endpoint"
    );
    assert_eq!(serde_json::to_value(&snapshot[0]).unwrap()["status"], "completed");
    let stored = serde_json::to_string(&snapshot).unwrap();
    let back: Vec<seshat_tools_work::tasks::Task> = serde_json::from_str(&stored).unwrap();
    assert_eq!(back, snapshot);

    let resumed = Run::with(Tasks::from_snapshot(back));
    assert_eq!(resumed.board.snapshot(), snapshot);
    let next = resumed
        .ok(
            "task_create",
            json!({"subject": "After the resume", "description": "d"}),
        )
        .await;
    assert_eq!(next, "Created task #4: After the resume", "ids go on after the highest");
}

#[tokio::test]
async fn timestamps_come_from_the_injected_clock() {
    let now = Arc::new(AtomicU64::new(1_000));
    let board = Tasks::new().with_clock({
        let now = Arc::clone(&now);
        move || now.load(Ordering::SeqCst)
    });
    let run = Run::with(board);
    run.ok("task_create", json!({"subject": "A", "description": "a"})).await;
    now.store(5_000, Ordering::SeqCst);
    run.ok("task_update", json!({"taskId": "1", "status": "in_progress"}))
        .await;
    let task = run.board.get("1").unwrap();
    assert_eq!((task.created_at, task.updated_at), (1_000, 5_000));
}
