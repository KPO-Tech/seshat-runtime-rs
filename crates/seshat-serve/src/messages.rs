//! A conversation's messages as the frontend's `Message` type: a role, and content blocks of `text`, `thinking`,
//! `tool_use` and `tool_result` (whose content is one string).

use std::collections::HashMap;

use serde_json::{Value, json};
use seshat_core_types::{ContentBlock, Message, Role};
use seshat_host::CallChanges;

/// The messages of a session, in the frontend's shape.
#[must_use]
pub fn messages_json(messages: &[Message]) -> Vec<Value> {
    messages.iter().map(message_json).collect()
}

/// Says in a call's `metadata` the files it changed (25.4): `changed_files`, and whether there were more.
pub(crate) fn say_changes(metadata: &mut Value, changes: &CallChanges) {
    metadata["changed_files"] = json!(changes.files);
    if changes.truncated {
        metadata["changed_files_truncated"] = Value::Bool(true);
    }
}

/// Gives each result of these messages, in the frontend's shape, the files its call changed.
pub(crate) fn with_changes(messages: &mut [Value], by_call: &HashMap<String, CallChanges>) {
    if by_call.is_empty() {
        return;
    }
    let blocks = messages
        .iter_mut()
        .filter_map(|message| message["content"].as_array_mut())
        .flatten();
    for block in blocks {
        let changed = block["tool_use_id"].as_str().and_then(|id| by_call.get(id));
        if let Some(changed) = changed.filter(|_| block["type"] == "tool_result") {
            say_changes(&mut block["metadata"], changed);
        }
    }
}

fn message_json(message: &Message) -> Value {
    let role = if message.role == Role::Assistant {
        "assistant"
    } else {
        "user"
    };
    let content: Vec<Value> = message.content.iter().map(block_json).collect();
    json!({"role": role, "content": content})
}

fn block_json(block: &ContentBlock) -> Value {
    match block {
        ContentBlock::Text { text } => json!({"type": "text", "text": text}),
        ContentBlock::Thinking { thinking, .. } => json!({"type": "thinking", "thinking": thinking}),
        ContentBlock::ToolUse { id, name, input, .. } => {
            json!({"type": "tool_use", "id": id.as_str(), "name": name, "input": input})
        }
        ContentBlock::ToolResult {
            tool_use_id,
            content,
            is_error,
        } => {
            // A screenshot comes back as the live frames gave it, so the page draws it after a reload too.
            let mut value = json!({
                "type": "tool_result",
                "tool_use_id": tool_use_id.as_str(),
                "content": seshat_host::tool_result_text(content),
            });
            if *is_error {
                value["is_error"] = Value::Bool(true);
            }
            value
        }
        // An image the person attached is not drawn from the transcript by this frontend path.
        _ => json!({"type": "text", "text": "[image]"}),
    }
}
