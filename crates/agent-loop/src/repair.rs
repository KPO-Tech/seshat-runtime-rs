//! Making a transcript valid before it is sent: every tool call answered once, no answer without a call.

use seshat_core_types::{ContentBlock, Message, Role, ToolUseId};

/// The result given to a call a past run never answered: nobody knows whether it ran.
pub const INTERRUPTED: &str = "interrupted before it returned a result: it may or may not have run; check the current state before running it again";

/// Returns `messages` with every tool call answered exactly once, as providers require.
///
/// After an assistant message with tool calls, the next user message must hold a result for each call. A missing one
/// gets an [`INTERRUPTED`] error result, put first in that message (or in a new user message when none follows). A
/// result that answers no open call (an orphan, or a second answer) is removed, and so is a user message left empty.
/// A valid transcript comes back unchanged.
///
/// ```
/// use seshat_agent_loop::repair_transcript;
/// use seshat_core_types::{ContentBlock, Message, Role};
/// use serde_json::json;
///
/// let call = ContentBlock::ToolUse { id: "c1".into(), name: "list".into(), input: json!({}), provider_data: None };
/// let repaired = repair_transcript(vec![Message::user("hi"), Message::new(Role::Assistant, vec![call])]);
/// assert_eq!(repaired.len(), 3);
/// assert_eq!(repaired[2].tool_results().next().map(|result| result.is_error), Some(true));
/// ```
#[must_use]
pub fn repair_transcript(messages: Vec<Message>) -> Vec<Message> {
    repair(messages).0
}

/// [`repair_transcript`], and whether it changed anything (so a store rewrites a session only when needed).
pub(crate) fn repair(messages: Vec<Message>) -> (Vec<Message>, bool) {
    let mut changed = false;
    let mut out = Vec::with_capacity(messages.len() + 1);
    // The calls of the last assistant message that still wait for their result.
    let mut open: Vec<ToolUseId> = Vec::new();
    for message in messages {
        match message.role {
            Role::Assistant => {
                if !open.is_empty() {
                    changed = true;
                    out.push(Message::new(Role::User, interrupted(&mut open)));
                }
                open = message.tool_uses().map(|call| call.id.clone()).collect();
                out.push(message);
            }
            Role::User => {
                let mut kept = Vec::with_capacity(message.content.len());
                for block in message.content {
                    if let ContentBlock::ToolResult { tool_use_id, .. } = &block {
                        let Some(position) = open.iter().position(|id| id == tool_use_id) else {
                            changed = true;
                            continue;
                        };
                        open.remove(position);
                    }
                    kept.push(block);
                }
                // This is the message that answers the calls: whatever is still open is answered here, first.
                let mut content = interrupted(&mut open);
                changed |= !content.is_empty();
                content.extend(kept);
                if content.is_empty() {
                    changed = true;
                } else {
                    out.push(Message::new(Role::User, content));
                }
            }
        }
    }
    if !open.is_empty() {
        changed = true;
        out.push(Message::new(Role::User, interrupted(&mut open)));
    }
    (out, changed)
}

fn interrupted(open: &mut Vec<ToolUseId>) -> Vec<ContentBlock> {
    open.drain(..)
        .map(|id| ContentBlock::tool_error(id, INTERRUPTED))
        .collect()
}
