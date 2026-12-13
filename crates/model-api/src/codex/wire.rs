//! The Responses API request body the Codex backend takes, built from a [`ModelRequest`].

use serde_json::{Value, json};
use seshat_core_types::{ContentBlock, ImageSource, Message, Role, ToolResultContent};

use crate::ModelRequest;

/// What the backend gets when the request has no system prompt: it requires instructions.
const DEFAULT_INSTRUCTIONS: &str = "You are a helpful assistant.";

/// The body for `model`. `store` is always false: the Codex backend refuses anything else.
pub(crate) fn body(model: &str, request: &ModelRequest) -> Value {
    let instructions = request
        .system
        .as_deref()
        .filter(|text| !text.trim().is_empty())
        .unwrap_or(DEFAULT_INSTRUCTIONS);
    let mut body = json!({
        "model": model,
        "instructions": instructions,
        "input": input(&request.messages),
        "stream": true,
        "store": false,
    });
    if !request.tools.is_empty() {
        let tools: Vec<Value> = request
            .tools
            .iter()
            .map(|tool| {
                json!({
                    "type": "function",
                    "name": tool.name,
                    "description": tool.description,
                    "parameters": tool.input_schema,
                    "strict": false,
                })
            })
            .collect();
        body["tools"] = Value::Array(tools);
    }
    body
}

/// The conversation as input items: messages, function calls and their outputs, in order.
fn input(messages: &[Message]) -> Vec<Value> {
    let mut items = Vec::new();
    for message in messages {
        match message.role {
            Role::User => {
                let text = message.text();
                if !text.trim().is_empty() {
                    items.push(json!({
                        "type": "message", "role": "user",
                        "content": [{"type": "input_text", "text": text}],
                    }));
                }
                for block in &message.content {
                    if let ContentBlock::ToolResult {
                        tool_use_id, content, ..
                    } = block
                    {
                        items.push(json!({
                            "type": "function_call_output",
                            "call_id": tool_use_id.as_str(),
                            "output": function_output(content),
                        }));
                    }
                }
            }
            Role::Assistant => {
                for block in &message.content {
                    match block {
                        ContentBlock::Text { text } if !text.trim().is_empty() => items.push(json!({
                            "type": "message", "role": "assistant",
                            "content": [{"type": "output_text", "text": text}],
                        })),
                        ContentBlock::ToolUse { id, name, input, .. } => items.push(json!({
                            "type": "function_call",
                            "call_id": id.as_str(),
                            "name": name,
                            "arguments": input.to_string(),
                        })),
                        _ => {}
                    }
                }
            }
        }
    }
    items
}

/// A tool result as a function output: plain text, or, when it holds images, a list of text and image items.
fn function_output(content: &[ToolResultContent]) -> Value {
    let text = || {
        content
            .iter()
            .filter_map(|part| match part {
                ToolResultContent::Text { text } => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    if !content
        .iter()
        .any(|part| matches!(part, ToolResultContent::Image { .. }))
    {
        return Value::String(text());
    }
    let parts = content
        .iter()
        .filter_map(|part| match part {
            ToolResultContent::Text { text } => Some(json!({"type": "input_text", "text": text})),
            ToolResultContent::Image { source } => {
                let url = match source {
                    ImageSource::Base64 { media_type, data } => format!("data:{media_type};base64,{data}"),
                    ImageSource::Url { url } => url.clone(),
                    _ => return None,
                };
                Some(json!({"type": "input_image", "image_url": url}))
            }
            _ => None,
        })
        .collect();
    Value::Array(parts)
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use seshat_core_types::{ContentBlock, ImageSource, Message, Role, ToolResultContent, ToolSpec};

    use super::body;
    use crate::ModelRequest;

    #[test]
    fn the_conversation_becomes_input_items() {
        let request = ModelRequest::new(vec![
            Message::user("List the files."),
            Message::new(
                Role::Assistant,
                vec![
                    ContentBlock::text("Looking."),
                    ContentBlock::ToolUse {
                        id: "call_1".into(),
                        name: "list_dir".into(),
                        input: json!({"path": "."}),
                        provider_data: None,
                    },
                ],
            ),
            Message::new(Role::User, vec![ContentBlock::tool_result("call_1", "a.txt")]),
        ])
        .with_tools(vec![ToolSpec::new("list_dir", "Lists.", json!({"type": "object"}))]);
        let body = body("gpt-x", &request);
        assert_eq!(body["store"], false);
        assert_eq!(body["stream"], true);
        assert_eq!(body["instructions"], "You are a helpful assistant.");
        assert_eq!(
            body["input"],
            json!([
                {"type": "message", "role": "user", "content": [{"type": "input_text", "text": "List the files."}]},
                {"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": "Looking."}]},
                {"type": "function_call", "call_id": "call_1", "name": "list_dir", "arguments": "{\"path\":\".\"}"},
                {"type": "function_call_output", "call_id": "call_1", "output": "a.txt"},
            ])
        );
        assert_eq!(body["tools"][0]["name"], "list_dir");
        assert_eq!(body["tools"][0]["parameters"], json!({"type": "object"}));
    }

    #[test]
    fn a_result_with_an_image_is_sent_as_items() {
        let result = ContentBlock::ToolResult {
            tool_use_id: "call_2".into(),
            content: vec![
                ToolResultContent::Text {
                    text: "`a.png`: PNG image".into(),
                },
                ToolResultContent::Image {
                    source: ImageSource::Base64 {
                        media_type: "image/png".into(),
                        data: "iVBOR".into(),
                    },
                },
            ],
            is_error: false,
        };
        let body = body(
            "gpt-x",
            &ModelRequest::new(vec![Message::new(Role::User, vec![result])]),
        );
        assert_eq!(
            body["input"][0]["output"],
            json!([
                {"type": "input_text", "text": "`a.png`: PNG image"},
                {"type": "input_image", "image_url": "data:image/png;base64,iVBOR"},
            ])
        );
    }
}
