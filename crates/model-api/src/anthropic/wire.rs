//! The Messages API request body, built from a [`ModelRequest`] by borrowing it.

use serde::Serialize;
use serde_json::Value;
use seshat_core_types::{ContentBlock, ImageSource, Message, Role, ToolResultContent, ToolSpec};

use super::AnthropicConfig;
use crate::ModelRequest;

#[derive(Serialize)]
pub(crate) struct Body<'a> {
    model: &'a str,
    max_tokens: u32,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    system: Vec<SystemBlock<'a>>,
    messages: Vec<WireMessage<'a>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    tools: Vec<WireTool<'a>>,
    stream: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    temperature: Option<f32>,
    #[serde(skip_serializing_if = "<[String]>::is_empty")]
    stop_sequences: &'a [String],
    #[serde(skip_serializing_if = "Option::is_none")]
    thinking: Option<Thinking>,
}

/// Marks the end of a prefix the API caches.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
struct CacheControl {
    #[serde(rename = "type")]
    kind: &'static str,
}

const EPHEMERAL: CacheControl = CacheControl { kind: "ephemeral" };

#[derive(Serialize)]
struct SystemBlock<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    text: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    cache_control: Option<CacheControl>,
}

#[derive(Serialize)]
struct Thinking {
    #[serde(rename = "type")]
    kind: &'static str,
    budget_tokens: u32,
}

#[derive(Serialize)]
struct WireMessage<'a> {
    role: &'static str,
    content: Vec<Block<'a>>,
}

#[derive(Serialize)]
struct Block<'a> {
    #[serde(flatten)]
    kind: BlockKind<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cache_control: Option<CacheControl>,
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum BlockKind<'a> {
    Text {
        text: &'a str,
    },
    Image {
        source: Source<'a>,
    },
    ToolUse {
        id: &'a str,
        name: &'a str,
        input: &'a Value,
    },
    ToolResult {
        tool_use_id: &'a str,
        content: Vec<ResultPart<'a>>,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        is_error: bool,
    },
    Thinking {
        thinking: &'a str,
        signature: &'a str,
    },
    RedactedThinking {
        data: &'a str,
    },
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Source<'a> {
    Base64 { media_type: &'a str, data: &'a str },
    Url { url: &'a str },
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ResultPart<'a> {
    Text { text: &'a str },
    Image { source: Source<'a> },
}

#[derive(Serialize)]
struct WireTool<'a> {
    name: &'a str,
    description: &'a str,
    input_schema: &'a Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    cache_control: Option<CacheControl>,
}

/// The request body for `request`. It borrows the request: nothing of the conversation is copied.
pub(crate) fn body<'a>(config: &'a AnthropicConfig, request: &'a ModelRequest) -> Body<'a> {
    let cache = config.prompt_cache.then_some(EPHEMERAL);
    let system = match request.system.as_deref() {
        Some(text) if !text.is_empty() => vec![SystemBlock {
            kind: "text",
            text,
            cache_control: cache,
        }],
        _ => Vec::new(),
    };
    let mut tools: Vec<_> = request.tools.iter().map(wire_tool).collect();
    let mut messages: Vec<_> = request.messages.iter().filter_map(wire_message).collect();
    // The last tool and the last block of the conversation end the cached prefixes: the next turn reuses both.
    if let Some(tool) = tools.last_mut() {
        tool.cache_control = cache;
    }
    if let Some(block) = messages.last_mut().and_then(|message| message.content.last_mut()) {
        block.cache_control = cache;
    }
    Body {
        model: &config.model,
        max_tokens: request.options.max_tokens.unwrap_or(config.default_max_tokens),
        system,
        messages,
        tools,
        stream: true,
        temperature: request.options.temperature,
        stop_sequences: &request.options.stop_sequences,
        thinking: config.thinking_budget.map(|budget_tokens| Thinking {
            kind: "enabled",
            budget_tokens,
        }),
    }
}

fn wire_tool(spec: &ToolSpec) -> WireTool<'_> {
    WireTool {
        name: &spec.name,
        description: &spec.description,
        input_schema: &spec.input_schema,
        cache_control: None,
    }
}

/// A message, or `None` when nothing in it can be sent.
fn wire_message(message: &Message) -> Option<WireMessage<'_>> {
    let (role, blocks): (_, Vec<_>) = match message.role {
        // Tool results must come first in a user message.
        Role::User => {
            let results = message
                .content
                .iter()
                .filter(|block| matches!(block, ContentBlock::ToolResult { .. }));
            let others = message
                .content
                .iter()
                .filter(|block| !matches!(block, ContentBlock::ToolResult { .. }));
            ("user", results.chain(others).filter_map(user_block).collect())
        }
        Role::Assistant => (
            "assistant",
            message.content.iter().filter_map(assistant_block).collect(),
        ),
    };
    (!blocks.is_empty()).then_some(WireMessage { role, content: blocks })
}

fn user_block(block: &ContentBlock) -> Option<Block<'_>> {
    let kind = match block {
        ContentBlock::Text { text } if !text.is_empty() => BlockKind::Text { text },
        ContentBlock::Image { source } => BlockKind::Image {
            source: source_of(source)?,
        },
        ContentBlock::ToolResult {
            tool_use_id,
            content,
            is_error,
        } => BlockKind::ToolResult {
            tool_use_id: tool_use_id.as_str(),
            content: content.iter().filter_map(result_part).collect(),
            is_error: *is_error,
        },
        _ => return None,
    };
    Some(Block {
        kind,
        cache_control: None,
    })
}

fn assistant_block(block: &ContentBlock) -> Option<Block<'_>> {
    let kind = match block {
        ContentBlock::Text { text } if !text.is_empty() => BlockKind::Text { text },
        ContentBlock::ToolUse { id, name, input, .. } => BlockKind::ToolUse {
            id: id.as_str(),
            name,
            input,
        },
        ContentBlock::Thinking {
            thinking,
            provider_data,
        } => thinking_block(thinking, provider_data.as_ref())?,
        _ => return None,
    };
    Some(Block {
        kind,
        cache_control: None,
    })
}

/// A thinking block goes back only as the API gave it: signed, or redacted. One without either was not produced by
/// this API and is dropped, since the API would reject it.
fn thinking_block<'a>(thinking: &'a str, provider_data: Option<&'a Value>) -> Option<BlockKind<'a>> {
    let data = provider_data?;
    if let Some(signature) = data.get("signature").and_then(Value::as_str) {
        return Some(BlockKind::Thinking { thinking, signature });
    }
    let redacted = data.get("redacted_data").and_then(Value::as_str)?;
    Some(BlockKind::RedactedThinking { data: redacted })
}

fn result_part(part: &ToolResultContent) -> Option<ResultPart<'_>> {
    match part {
        ToolResultContent::Text { text } => Some(ResultPart::Text { text }),
        ToolResultContent::Image { source } => Some(ResultPart::Image {
            source: source_of(source)?,
        }),
        _ => None,
    }
}

fn source_of(source: &ImageSource) -> Option<Source<'_>> {
    match source {
        ImageSource::Base64 { media_type, data } => Some(Source::Base64 { media_type, data }),
        ImageSource::Url { url } => Some(Source::Url { url }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};
    use seshat_core_types::{ContentBlock, ImageSource, Message, Role, ToolResultContent, ToolSpec};

    use super::body;
    use crate::anthropic::AnthropicConfig;
    use crate::{ModelOptions, ModelRequest};

    fn encode(config: &AnthropicConfig, request: &ModelRequest) -> Value {
        serde_json::to_value(body(config, request)).unwrap()
    }

    fn uncached() -> AnthropicConfig {
        AnthropicConfig::new("http://localhost", "claude-test").with_prompt_cache(false)
    }

    #[test]
    fn minimal_request_uses_the_default_max_tokens() {
        let request = ModelRequest::new(vec![Message::user("Hello")]);
        assert_eq!(
            encode(&uncached(), &request),
            json!({
                "model": "claude-test",
                "max_tokens": 8192,
                "messages": [{"role": "user", "content": [{"type": "text", "text": "Hello"}]}],
                "stream": true,
            })
        );
    }

    #[test]
    fn options_and_thinking() {
        let options = ModelOptions {
            max_tokens: Some(2000),
            temperature: None,
            stop_sequences: vec!["END".into()],
            ..ModelOptions::default()
        };
        let request = ModelRequest::new(vec![Message::user("hi")]).with_options(options);
        let encoded = encode(&uncached().with_thinking_budget(1024), &request);
        assert_eq!(encoded["max_tokens"], 2000);
        assert_eq!(encoded["stop_sequences"], json!(["END"]));
        assert_eq!(encoded["thinking"], json!({"type": "enabled", "budget_tokens": 1024}));
        assert!(encoded.get("temperature").is_none());
    }

    #[test]
    fn a_tool_round_trip_with_signed_and_redacted_thinking() {
        let request = ModelRequest::new(vec![
            Message::user("Read a"),
            Message::new(
                Role::Assistant,
                vec![
                    ContentBlock::Thinking {
                        thinking: "plan".into(),
                        provider_data: Some(json!({"signature": "sig"})),
                    },
                    ContentBlock::Thinking {
                        thinking: String::new(),
                        provider_data: Some(json!({"redacted_data": "xyz"})),
                    },
                    ContentBlock::Thinking {
                        thinking: "from another model".into(),
                        provider_data: None,
                    },
                    ContentBlock::text(""),
                    ContentBlock::ToolUse {
                        id: "toolu_1".into(),
                        name: "read_file".into(),
                        input: json!({"path": "a"}),
                        provider_data: None,
                    },
                ],
            ),
            Message::new(
                Role::User,
                vec![
                    ContentBlock::text("quickly"),
                    ContentBlock::ToolResult {
                        tool_use_id: "toolu_1".into(),
                        content: vec![
                            ToolResultContent::Text { text: "line 1".into() },
                            ToolResultContent::Image {
                                source: ImageSource::Base64 {
                                    media_type: "image/png".into(),
                                    data: "AAAA".into(),
                                },
                            },
                        ],
                        is_error: true,
                    },
                ],
            ),
        ]);
        assert_eq!(
            encode(&uncached(), &request)["messages"],
            json!([
                {"role": "user", "content": [{"type": "text", "text": "Read a"}]},
                {"role": "assistant", "content": [
                    {"type": "thinking", "thinking": "plan", "signature": "sig"},
                    {"type": "redacted_thinking", "data": "xyz"},
                    {"type": "tool_use", "id": "toolu_1", "name": "read_file", "input": {"path": "a"}},
                ]},
                {"role": "user", "content": [
                    {"type": "tool_result", "tool_use_id": "toolu_1", "is_error": true, "content": [
                        {"type": "text", "text": "line 1"},
                        {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "AAAA"}},
                    ]},
                    {"type": "text", "text": "quickly"},
                ]},
            ])
        );
    }

    #[test]
    fn prompt_cache_marks_system_last_tool_and_last_block() {
        let tools = vec![
            ToolSpec::new("a", "A.", json!({"type": "object"})),
            ToolSpec::new("b", "B.", json!({"type": "object"})),
        ];
        let request = ModelRequest::new(vec![
            Message::user("first"),
            Message::assistant("ok"),
            Message::new(Role::User, vec![ContentBlock::text("one"), ContentBlock::text("two")]),
        ])
        .with_system("Be brief.")
        .with_tools(tools);
        let encoded = encode(&AnthropicConfig::new("http://localhost", "m"), &request);
        let ephemeral = json!({"type": "ephemeral"});

        assert_eq!(
            encoded["system"],
            json!([{"type": "text", "text": "Be brief.", "cache_control": ephemeral}])
        );
        assert!(encoded["tools"][0].get("cache_control").is_none());
        assert_eq!(encoded["tools"][1]["cache_control"], ephemeral);
        let messages = encoded["messages"].as_array().unwrap();
        assert!(messages[0]["content"][0].get("cache_control").is_none());
        assert!(messages[2]["content"][0].get("cache_control").is_none());
        assert_eq!(messages[2]["content"][1]["cache_control"], ephemeral);
        assert_eq!(messages[2]["content"][1]["text"], "two");
    }

    #[test]
    fn a_message_with_nothing_to_send_is_dropped() {
        let request = ModelRequest::new(vec![
            Message::user("hi"),
            Message::new(
                Role::Assistant,
                vec![ContentBlock::Thinking {
                    thinking: "x".into(),
                    provider_data: None,
                }],
            ),
        ]);
        assert_eq!(encode(&uncached(), &request)["messages"].as_array().unwrap().len(), 1);
    }
}
