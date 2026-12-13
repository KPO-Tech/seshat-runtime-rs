//! The Chat Completions request body, built from a [`ModelRequest`] by borrowing it.

use std::borrow::Cow;

use serde::Serialize;
use seshat_core_types::{ContentBlock, ImageSource, Message, Role, ToolResultContent, ToolSpec};

use super::{MaxTokensField, OpenAiConfig};
use crate::{ModelRequest, Reasoning};

#[derive(Serialize)]
pub(crate) struct Body<'a> {
    model: &'a str,
    messages: Vec<WireMessage<'a>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    tools: Vec<WireTool<'a>>,
    stream: bool,
    stream_options: StreamOptions,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_tokens: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_completion_tokens: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    temperature: Option<f32>,
    #[serde(skip_serializing_if = "<[String]>::is_empty")]
    stop: &'a [String],
    /// Fields of the host's choosing, sent when reasoning is asked to be minimal.
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    extra: Option<&'a serde_json::Map<String, serde_json::Value>>,
}

#[derive(Serialize)]
struct StreamOptions {
    include_usage: bool,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(tag = "role", rename_all = "snake_case")]
enum WireMessage<'a> {
    System {
        content: &'a str,
    },
    User {
        content: UserContent<'a>,
    },
    Assistant {
        #[serde(skip_serializing_if = "Option::is_none")]
        content: Option<String>,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        tool_calls: Vec<WireToolCall<'a>>,
    },
    Tool {
        tool_call_id: &'a str,
        content: String,
    },
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(untagged)]
enum UserContent<'a> {
    Text(&'a str),
    Parts(Vec<Part<'a>>),
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Part<'a> {
    Text { text: &'a str },
    ImageUrl { image_url: ImageUrl<'a> },
}

#[derive(Debug, PartialEq, Serialize)]
struct ImageUrl<'a> {
    url: Cow<'a, str>,
}

#[derive(Debug, PartialEq, Serialize)]
struct WireToolCall<'a> {
    id: &'a str,
    #[serde(rename = "type")]
    kind: &'static str,
    function: WireFunction<'a>,
}

#[derive(Debug, PartialEq, Serialize)]
struct WireFunction<'a> {
    name: &'a str,
    arguments: String,
}

#[derive(Serialize)]
struct WireTool<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    function: WireToolFunction<'a>,
}

#[derive(Serialize)]
struct WireToolFunction<'a> {
    name: &'a str,
    description: &'a str,
    parameters: &'a serde_json::Value,
}

/// The request body for `request`. It borrows the request: nothing of the conversation is copied but the joined texts.
pub(crate) fn body<'a>(config: &'a OpenAiConfig, request: &'a ModelRequest) -> Body<'a> {
    let mut messages = Vec::with_capacity(request.messages.len() + 1);
    if let Some(system) = &request.system {
        messages.push(WireMessage::System { content: system });
    }
    for message in &request.messages {
        push_message(message, &mut messages);
    }
    let max_tokens = request.options.max_tokens;
    Body {
        model: &config.model,
        messages,
        tools: request.tools.iter().map(wire_tool).collect(),
        stream: true,
        stream_options: StreamOptions { include_usage: true },
        max_tokens: max_tokens.filter(|_| config.max_tokens_field == MaxTokensField::MaxTokens),
        max_completion_tokens: max_tokens.filter(|_| config.max_tokens_field == MaxTokensField::MaxCompletionTokens),
        temperature: request.options.temperature,
        stop: &request.options.stop_sequences,
        extra: (request.options.reasoning == Reasoning::Minimal)
            .then_some(config.minimal_reasoning.as_ref())
            .flatten(),
    }
}

fn wire_tool(spec: &ToolSpec) -> WireTool<'_> {
    WireTool {
        kind: "function",
        function: WireToolFunction {
            name: &spec.name,
            description: &spec.description,
            parameters: &spec.input_schema,
        },
    }
}

fn push_message<'a>(message: &'a Message, out: &mut Vec<WireMessage<'a>>) {
    match message.role {
        Role::Assistant => push_assistant(message, out),
        Role::User => push_user(message, out),
    }
}

fn push_assistant<'a>(message: &'a Message, out: &mut Vec<WireMessage<'a>>) {
    let text: String = message.content.iter().filter_map(ContentBlock::as_text).collect();
    let tool_calls: Vec<_> = message
        .tool_uses()
        .map(|call| WireToolCall {
            id: call.id.as_str(),
            kind: "function",
            function: WireFunction {
                name: call.name,
                arguments: call.input.to_string(),
            },
        })
        .collect();
    // Servers reject an assistant message with neither content nor tool calls.
    let content = (!text.is_empty() || tool_calls.is_empty()).then_some(text);
    out.push(WireMessage::Assistant { content, tool_calls });
}

fn push_user<'a>(message: &'a Message, out: &mut Vec<WireMessage<'a>>) {
    // Tool results answer the previous assistant message, so they come first. A `tool` message takes text only: the
    // images of tool results move to the user message that follows.
    let mut parts = Vec::new();
    for block in &message.content {
        if let ContentBlock::ToolResult {
            tool_use_id, content, ..
        } = block
        {
            let mut text = String::new();
            for item in content {
                match item {
                    ToolResultContent::Text { text: piece } => text.push_str(piece),
                    ToolResultContent::Image { source } => parts.push(image_part(source)),
                    _ => {}
                }
            }
            out.push(WireMessage::Tool {
                tool_call_id: tool_use_id.as_str(),
                content: text,
            });
        }
    }
    for block in &message.content {
        match block {
            ContentBlock::Text { text } => parts.push(Part::Text { text }),
            ContentBlock::Image { source } => parts.push(image_part(source)),
            _ => {}
        }
    }
    let content = match parts.as_slice() {
        [] => return,
        [Part::Text { text }] => UserContent::Text(text),
        _ => UserContent::Parts(parts),
    };
    out.push(WireMessage::User { content });
}

fn image_part(source: &ImageSource) -> Part<'_> {
    let url = match source {
        ImageSource::Url { url } => Cow::Borrowed(url.as_str()),
        ImageSource::Base64 { media_type, data } => Cow::Owned(format!("data:{media_type};base64,{data}")),
        // A source this provider does not know is sent as an empty URL, which the server reports.
        _ => Cow::Borrowed(""),
    };
    Part::ImageUrl {
        image_url: ImageUrl { url },
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};
    use seshat_core_types::{ContentBlock, ImageSource, Message, Role, ToolResultContent, ToolSpec};

    use super::body;
    use crate::openai::{MaxTokensField, OpenAiConfig};
    use crate::{ModelOptions, ModelRequest, Reasoning};

    fn encode(config: &OpenAiConfig, request: &ModelRequest) -> Value {
        serde_json::to_value(body(config, request)).unwrap()
    }

    fn config() -> OpenAiConfig {
        OpenAiConfig::new("http://localhost", "gpt-test")
    }

    #[test]
    fn minimal_reasoning_adds_the_hosts_fields_only_when_asked() {
        let config = config().with_minimal_reasoning(json!({"thinking": {"type": "disabled"}}));
        let mut request = ModelRequest::new(vec![Message::user("Hello")]);
        assert!(
            encode(&config, &request).get("thinking").is_none(),
            "not asked, not sent"
        );
        request.options.reasoning = Reasoning::Minimal;
        assert_eq!(encode(&config, &request)["thinking"], json!({"type": "disabled"}));
        // A host that named no switch sends nothing, whatever is asked.
        assert!(encode(&self::config(), &request).get("thinking").is_none());
    }

    #[test]
    fn minimal_request() {
        let request = ModelRequest::new(vec![Message::user("Hello")]);
        assert_eq!(
            encode(&config(), &request),
            json!({
                "model": "gpt-test",
                "messages": [{"role": "user", "content": "Hello"}],
                "stream": true,
                "stream_options": {"include_usage": true},
            })
        );
    }

    #[test]
    fn system_tools_and_options() {
        let options = ModelOptions {
            max_tokens: Some(100),
            temperature: Some(0.2),
            stop_sequences: vec!["END".into()],
            ..ModelOptions::default()
        };
        let schema = json!({"type": "object", "properties": {}});
        let request = ModelRequest::new(vec![Message::user("hi")])
            .with_system("Be brief.")
            .with_tools(vec![ToolSpec::new("list", "List a folder.", schema.clone())])
            .with_options(options);

        let encoded = encode(&config(), &request);
        assert_eq!(
            encoded["messages"][0],
            json!({"role": "system", "content": "Be brief."})
        );
        assert_eq!(
            encoded["tools"],
            json!([{"type": "function", "function": {"name": "list", "description": "List a folder.", "parameters": schema}}])
        );
        assert_eq!(encoded["max_tokens"], json!(100));
        assert!(encoded.get("max_completion_tokens").is_none());
        // The bytes sent: `to_value` would widen the f32 to 0.20000000298..., `to_vec` writes it as typed.
        let sent = String::from_utf8(serde_json::to_vec(&body(&config(), &request)).unwrap()).unwrap();
        assert!(sent.contains(r#""temperature":0.2,"#), "{sent}");
        assert_eq!(encoded["stop"], json!(["END"]));

        let reasoning = config().with_max_tokens_field(MaxTokensField::MaxCompletionTokens);
        let encoded = encode(&reasoning, &request);
        assert_eq!(encoded["max_completion_tokens"], json!(100));
        assert!(encoded.get("max_tokens").is_none());
    }

    #[test]
    fn a_tool_round_trip() {
        let request = ModelRequest::new(vec![
            Message::user("Read a"),
            Message::new(
                Role::Assistant,
                vec![
                    ContentBlock::Thinking {
                        thinking: "not sent".into(),
                        provider_data: None,
                    },
                    ContentBlock::text("Reading."),
                    ContentBlock::ToolUse {
                        id: "call_1".into(),
                        name: "read_file".into(),
                        input: json!({"path": "a"}),
                        provider_data: None,
                    },
                ],
            ),
            Message::new(
                Role::User,
                vec![
                    ContentBlock::text("and be quick"),
                    ContentBlock::ToolResult {
                        tool_use_id: "call_1".into(),
                        content: vec![
                            ToolResultContent::Text { text: "line 1".into() },
                            ToolResultContent::Image {
                                source: ImageSource::Base64 {
                                    media_type: "image/png".into(),
                                    data: "AAAA".into(),
                                },
                            },
                        ],
                        is_error: false,
                    },
                ],
            ),
        ]);
        assert_eq!(
            encode(&config(), &request)["messages"],
            json!([
                {"role": "user", "content": "Read a"},
                {"role": "assistant", "content": "Reading.", "tool_calls": [
                    {"id": "call_1", "type": "function", "function": {"name": "read_file", "arguments": "{\"path\":\"a\"}"}},
                ]},
                {"role": "tool", "tool_call_id": "call_1", "content": "line 1"},
                {"role": "user", "content": [
                    {"type": "image_url", "image_url": {"url": "data:image/png;base64,AAAA"}},
                    {"type": "text", "text": "and be quick"},
                ]},
            ])
        );
    }

    #[test]
    fn assistant_with_only_tool_calls_has_no_content_and_empty_assistant_has_empty_content() {
        let request = ModelRequest::new(vec![
            Message::new(
                Role::Assistant,
                vec![ContentBlock::ToolUse {
                    id: "c".into(),
                    name: "t".into(),
                    input: json!({}),
                    provider_data: None,
                }],
            ),
            Message::new(Role::User, vec![ContentBlock::tool_result("c", "ok")]),
            Message::new(
                Role::Assistant,
                vec![ContentBlock::Thinking {
                    thinking: "x".into(),
                    provider_data: None,
                }],
            ),
        ]);
        assert_eq!(
            encode(&config(), &request)["messages"],
            json!([
                {"role": "assistant", "tool_calls": [{"id": "c", "type": "function", "function": {"name": "t", "arguments": "{}"}}]},
                {"role": "tool", "tool_call_id": "c", "content": "ok"},
                {"role": "assistant", "content": ""},
            ])
        );
    }

    #[test]
    fn user_images_by_url_and_several_texts_are_parts() {
        let request = ModelRequest::new(vec![Message::new(
            Role::User,
            vec![
                ContentBlock::text("a"),
                ContentBlock::text("b"),
                ContentBlock::Image {
                    source: ImageSource::Url {
                        url: "https://example.com/x.png".into(),
                    },
                },
            ],
        )]);
        assert_eq!(
            encode(&config(), &request)["messages"][0]["content"],
            json!([
                {"type": "text", "text": "a"},
                {"type": "text", "text": "b"},
                {"type": "image_url", "image_url": {"url": "https://example.com/x.png"}},
            ])
        );
    }
}
