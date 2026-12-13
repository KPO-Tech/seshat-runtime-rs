//! The five tools over a [`Tasks`] board.

use std::fmt::Write as _;
use std::sync::Arc;

use serde_json::{Map, Value, json};
use seshat_core_types::ToolSpec;

use super::{NewTask, Patch, Task, TaskStatus, Tasks, Wanted};
use seshat_agent_tools::{Tool, ToolContext, ToolFuture, ToolOutput};

#[derive(Clone, Copy)]
enum Which {
    Create,
    Update,
    Get,
    List,
    Stop,
}

impl Which {
    fn name(self) -> &'static str {
        match self {
            Self::Create => "task_create",
            Self::Update => "task_update",
            Self::Get => "task_get",
            Self::List => "task_list",
            Self::Stop => "task_stop",
        }
    }
}

struct TaskTool {
    spec: ToolSpec,
    which: Which,
    board: Tasks,
}

pub(super) fn all(board: &Tasks) -> Vec<Arc<dyn Tool>> {
    let make = |which: Which, description: &str, schema: Value| -> Arc<dyn Tool> {
        Arc::new(TaskTool {
            spec: ToolSpec::new(which.name(), description.trim(), schema),
            which,
            board: board.clone(),
        })
    };
    let item_create = json!({
        "type": "object",
        "properties": {
            "subject": {"type": "string", "description": "A brief title for the task."},
            "description": {"type": "string", "description": "What needs to be done."},
            "activeForm": {"type": "string", "description": "Present continuous form shown while it runs (for example 'Running tests')."},
            "metadata": {"type": "object", "description": "Anything else to keep with the task."}
        },
        "required": ["subject", "description"]
    });
    let update_fields = json!({
        "taskId": {"type": "string", "description": "The id of the task to update."},
        "subject": {"type": "string", "description": "New subject."},
        "description": {"type": "string", "description": "New description."},
        "activeForm": {"type": "string", "description": "New present continuous form."},
        "status": {"type": "string", "enum": ["pending", "in_progress", "completed", "deleted"], "description": "New status."},
        "owner": {"type": "string", "description": "New owner."}
    });
    let mut single = update_fields.as_object().cloned().unwrap_or_default();
    single.insert(
        "addBlocks".to_owned(),
        json!({"type": "array", "items": {"type": "string"}, "description": "Ids of tasks this one blocks."}),
    );
    single.insert(
        "addBlockedBy".to_owned(),
        json!({"type": "array", "items": {"type": "string"}, "description": "Ids of tasks that block this one."}),
    );
    single.insert(
        "metadata".to_owned(),
        json!({"type": "object", "description": "Keys to merge; a null value deletes the key."}),
    );
    single.insert(
        "updates".to_owned(),
        json!({
            "type": "array",
            "description": "Update several tasks in one call, in order. Each item has taskId and the fields to change.",
            "items": {"type": "object", "properties": update_fields, "required": ["taskId"]}
        }),
    );
    let id_only = |what: &str| json!({"type": "object", "properties": {"task_id": {"type": "string", "description": what}}, "required": ["task_id"]});
    vec![
        make(
            Which::Create,
            include_str!("../../prompts/task_create.md"),
            json!({
                "type": "object",
                "properties": {
                    "subject": {"type": "string", "description": "A brief title for the task."},
                    "description": {"type": "string", "description": "What needs to be done."},
                    "activeForm": {"type": "string", "description": "Present continuous form shown while it runs."},
                    "metadata": {"type": "object", "description": "Anything else to keep with the task."},
                    "tasks": {"type": "array", "description": "Create several tasks in one call, in order. Use this instead of one call per task.", "items": item_create}
                }
            }),
        ),
        make(
            Which::Update,
            include_str!("../../prompts/task_update.md"),
            json!({"type": "object", "properties": single}),
        ),
        make(
            Which::Get,
            include_str!("../../prompts/task_get.md"),
            id_only("The id of the task."),
        ),
        make(
            Which::List,
            include_str!("../../prompts/task_list.md"),
            json!({
                "type": "object",
                "properties": {"status": {"type": "string", "enum": ["all", "running", "pending", "in_progress", "completed"], "description": "Only the tasks in this status; default all."}}
            }),
        ),
        make(
            Which::Stop,
            include_str!("../../prompts/task_stop.md"),
            id_only("The id of the task to remove."),
        ),
    ]
}

impl Tool for TaskTool {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    fn call<'a>(&'a self, input: Value, _ctx: &'a ToolContext) -> ToolFuture<'a> {
        let output = match self.which {
            Which::Create => self.create(&input),
            Which::Update => self.update(&input),
            Which::Get => self.get(&input),
            Which::List => self.list(&input),
            Which::Stop => self.stop(&input),
        };
        Box::pin(std::future::ready(output))
    }

    /// They change the session's checklist and nothing of the user's: no approval, and plan mode lets them through.
    fn read_only(&self) -> bool {
        true
    }
}

impl TaskTool {
    fn create(&self, input: &Value) -> ToolOutput {
        let items = match create_items(input) {
            Ok(items) => items,
            Err(message) => return ToolOutput::error(message),
        };
        let created = self.board.create(items);
        let lines: Vec<String> = created
            .iter()
            .map(|t| format!("Created task #{}: {}", t.id, t.subject))
            .collect();
        ToolOutput::text(lines.join("\n"))
    }

    fn update(&self, input: &Value) -> ToolOutput {
        let batch = input
            .get("updates")
            .and_then(Value::as_array)
            .filter(|list| !list.is_empty());
        let items: Vec<&Value> = match batch {
            Some(list) => list.iter().collect(),
            None => vec![input],
        };
        if batch.is_none() && text(input, "taskId").is_none() {
            return ToolOutput::error("taskId is required (or pass `updates` to change several tasks at once)");
        }
        let mut lines = Vec::new();
        let mut failed = false;
        for (index, item) in items.into_iter().enumerate() {
            let line = match patch_of(item) {
                Err(message) => Err(match batch {
                    Some(_) => format!("updates[{index}]: {message}"),
                    None => message,
                }),
                Ok((id, patch)) => self.board.update(&id, &patch).map(|done| told(&id, &done)),
            };
            match line {
                Ok(line) => lines.push(line),
                Err(message) => {
                    failed = true;
                    lines.push(format!("Not updated: {message}"));
                }
            }
        }
        let text = lines.join("\n");
        if failed {
            ToolOutput::error(text)
        } else {
            ToolOutput::text(text)
        }
    }

    fn get(&self, input: &Value) -> ToolOutput {
        let Some(id) = text(input, "task_id") else {
            return ToolOutput::error("`task_id` is required");
        };
        match self.board.get(&id) {
            Some(task) => ToolOutput::text(detail(&task)),
            None => ToolOutput::error(format!("task #{id} does not exist")),
        }
    }

    fn list(&self, input: &Value) -> ToolOutput {
        let wanted = text(input, "status").unwrap_or_else(|| "all".to_owned());
        let keep: fn(TaskStatus) -> bool = match wanted.as_str() {
            "all" => |_| true,
            "running" => |s| s != TaskStatus::Completed,
            "pending" => |s| s == TaskStatus::Pending,
            "in_progress" => |s| s == TaskStatus::InProgress,
            "completed" => |s| s == TaskStatus::Completed,
            other => {
                return ToolOutput::error(format!(
                    "`{other}` is not a status filter: use all, running, pending, in_progress or completed"
                ));
            }
        };
        let tasks: Vec<Task> = self.board.snapshot().into_iter().filter(|t| keep(t.status)).collect();
        if tasks.is_empty() {
            return ToolOutput::text(if wanted == "all" {
                "the task list is empty".to_owned()
            } else {
                format!("no task is {wanted}")
            });
        }
        let lines: Vec<String> = tasks.iter().map(summary).collect();
        ToolOutput::text(format!("{} task(s):\n{}", tasks.len(), lines.join("\n")))
    }

    fn stop(&self, input: &Value) -> ToolOutput {
        let Some(id) = text(input, "task_id") else {
            return ToolOutput::error("`task_id` is required");
        };
        let Some(task) = self.board.get(&id) else {
            return ToolOutput::error(format!("task #{id} does not exist"));
        };
        let patch = Patch {
            status: Some(Wanted::Deleted),
            ..Patch::default()
        };
        match self.board.update(&id, &patch) {
            Ok(_) => ToolOutput::text(format!("Removed task #{id}: {}", task.subject)),
            Err(message) => ToolOutput::error(message),
        }
    }
}

/// A non-blank string field.
fn text(input: &Value, key: &str) -> Option<String> {
    input
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// The tasks a `task_create` call asks for: the `tasks` list, or the single task of the top-level fields. All are
/// checked before any is created.
fn create_items(input: &Value) -> Result<Vec<NewTask>, String> {
    let one = |value: &Value, label: &str| -> Result<NewTask, String> {
        let (Some(subject), Some(description)) = (text(value, "subject"), text(value, "description")) else {
            return Err(format!("{label} needs a subject and a description"));
        };
        Ok(NewTask {
            subject,
            description,
            active_form: text(value, "activeForm"),
            metadata: value
                .get("metadata")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default(),
        })
    };
    match input
        .get("tasks")
        .and_then(Value::as_array)
        .filter(|list| !list.is_empty())
    {
        Some(list) => list
            .iter()
            .enumerate()
            .map(|(i, v)| one(v, &format!("tasks[{i}]")))
            .collect(),
        None => one(input, "the task").map(|task| vec![task]),
    }
}

/// The id and the changes of one `task_update` item.
fn patch_of(item: &Value) -> Result<(String, Patch), String> {
    let Some(id) = text(item, "taskId") else {
        return Err("it needs a taskId".to_owned());
    };
    let status = match text(item, "status").as_deref() {
        None => None,
        Some("pending") => Some(Wanted::Status(TaskStatus::Pending)),
        Some("in_progress") => Some(Wanted::Status(TaskStatus::InProgress)),
        Some("completed") => Some(Wanted::Status(TaskStatus::Completed)),
        Some("deleted") => Some(Wanted::Deleted),
        Some(other) => {
            return Err(format!(
                "`{other}` is not a status: use pending, in_progress, completed or deleted"
            ));
        }
    };
    let strings = |key: &str| -> Vec<String> {
        item.get(key)
            .and_then(Value::as_array)
            .map(|list| list.iter().filter_map(Value::as_str).map(str::to_owned).collect())
            .unwrap_or_default()
    };
    let raw = |key: &str| item.get(key).and_then(Value::as_str).map(str::to_owned);
    Ok((
        id,
        Patch {
            subject: raw("subject"),
            description: raw("description"),
            active_form: raw("activeForm"),
            status,
            owner: raw("owner"),
            metadata: item
                .get("metadata")
                .and_then(Value::as_object)
                .cloned()
                .map(|m: Map<String, Value>| m),
            add_blocks: strings("addBlocks"),
            add_blocked_by: strings("addBlockedBy"),
        },
    ))
}

/// What one update did, for the model.
fn told(id: &str, done: &super::Updated) -> String {
    if done.fields.is_empty() {
        return format!("Task #{id} unchanged");
    }
    let fields: Vec<String> = done
        .fields
        .iter()
        .map(|field| match (*field, done.status) {
            ("status", Some((from, to))) => format!("status ({} -> {})", from.word(), to.word()),
            (other, _) => other.to_owned(),
        })
        .collect();
    format!("Updated task #{id}: {}", fields.join(", "))
}

/// One line of the list.
fn summary(task: &Task) -> String {
    let mut line = format!("#{} [{}] {}", task.id, task.status.word(), task.subject);
    if let Some(owner) = &task.owner {
        let _ = write!(line, " ({owner})");
    }
    if !task.blocked_by.is_empty() {
        let ids: Vec<String> = task.blocked_by.iter().map(|id| format!("#{id}")).collect();
        let _ = write!(line, " - blocked by {}", ids.join(", "));
    }
    line
}

/// Every field of a task.
fn detail(task: &Task) -> String {
    let mut out = format!("#{} {}\nstatus: {}", task.id, task.subject, task.status.word());
    if let Some(form) = &task.active_form {
        let _ = write!(out, " ({form})");
    }
    if let Some(owner) = &task.owner {
        let _ = write!(out, "\nowner: {owner}");
    }
    let _ = write!(out, "\ndescription: {}", task.description);
    for (label, ids) in [("blocks", &task.blocks), ("blocked by", &task.blocked_by)] {
        if !ids.is_empty() {
            let ids: Vec<String> = ids.iter().map(|id| format!("#{id}")).collect();
            let _ = write!(out, "\n{label}: {}", ids.join(", "));
        }
    }
    if !task.metadata.is_empty() {
        let _ = write!(out, "\nmetadata: {}", Value::Object(task.metadata.clone()));
    }
    out
}
