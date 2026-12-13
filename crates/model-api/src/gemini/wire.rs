//! The generate-content request body, built from a [`ModelRequest`] by borrowing it.

use std::collections::HashMap;

use serde::Serialize;
use serde_json::{Value, json};
use seshat_core_types::{ContentBlock, ImageSource, Message, Role, ToolResultContent, ToolSpec};

use super::GeminiConfig;
use crate::ModelRequest;

#[derive(Serialize)]
pub(crate) struct Body<'a> {
    #[serde(rename = "systemInstruction", skip_serializing_if = "Option::is_none")]
    system_instruction: Option<Instruction<'a>>,
    contents: Vec<Content<'a>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    tools: Vec<ToolGroup<'a>>,
    #[serde(rename = "generationConfig")]
    generation_config: GenerationConfig<'a>,
}

#[derive(Serialize)]
struct Instruction<'a> {
    parts: [TextPart<'a>; 1],
}

#[derive(Serialize)]
struct TextPart<'a> {
    text: &'a str,
}

#[derive(Serialize)]
struct Content<'a> {
    role: &'static str,
    parts: Vec<Part<'a>>,
}

#[derive(Serialize)]
struct Part<'a> {
    #[serde(flatten)]
    kind: PartKind<'a>,
    #[serde(rename = "thoughtSignature", skip_serializing_if = "Option::is_none")]
    thought_signature: Option<&'a str>,
}

#[derive(Serialize)]
#[serde(untagged)]
enum PartKind<'a> {
    Text {
        text: &'a str,
    },
    Inline {
        #[serde(rename = "inlineData")]
        inline_data: Inline<'a>,
    },
    Call {
        #[serde(rename = "functionCall")]
        function_call: Call<'a>,
    },
    Response {
        #[serde(rename = "functionResponse")]
        function_response: Response<'a>,
    },
}

#[derive(Serialize)]
struct Inline<'a> {
    #[serde(rename = "mimeType")]
    mime_type: &'a str,
    data: &'a str,
}

#[derive(Serialize)]
struct Call<'a> {
    name: &'a str,
    args: &'a Value,
}

#[derive(Serialize)]
struct Response<'a> {
    name: &'a str,
    response: Value,
}

#[derive(Serialize)]
struct ToolGroup<'a> {
    #[serde(rename = "functionDeclarations")]
    function_declarations: Vec<Declaration<'a>>,
}

// `parametersJsonSchema` takes a full JSON schema, where `parameters` only takes the OpenAPI subset.
#[derive(Serialize)]
struct Declaration<'a> {
    name: &'a str,
    description: &'a str,
    #[serde(rename = "parametersJsonSchema")]
    parameters: &'a Value,
}

#[derive(Serialize)]
struct GenerationConfig<'a> {
    #[serde(rename = "maxOutputTokens", skip_serializing_if = "Option::is_none")]
    max_output_tokens: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    temperature: Option<f32>,
    #[serde(rename = "stopSequences", skip_serializing_if = "<[String]>::is_empty")]
    stop_sequences: &'a [String],
    #[serde(rename = "thinkingConfig", skip_serializing_if = "Option::is_none")]
    thinking_config: Option<ThinkingConfig>,
}

#[derive(Serialize)]
struct ThinkingConfig {
    #[serde(rename = "includeThoughts")]
    include_thoughts: bool,
    #[serde(rename = "thinkingBudget", skip_serializing_if = "Option::is_none")]
    thinking_budget: Option<i32>,
}

/// The request body for `request`. It borrows the request: nothing of the conversation is copied.
pub(crate) fn body<'a>(config: &'a GeminiConfig, request: &'a ModelRequest) -> Body<'a> {
    // A function response names the function it answers; the conversation only gives the id of the call.
    let names: HashMap<&str, &str> = request
        .messages
        .iter()
        .flat_map(|message| &message.content)
        .filter_map(|block| match block {
            ContentBlock::ToolUse { id, name, .. } => Some((id.as_str(), name.as_str())),
            _ => None,
        })
        .collect();
    let tools = if request.tools.is_empty() {
        Vec::new()
    } else {
        vec![ToolGroup {
            function_declarations: request.tools.iter().map(declaration).collect(),
        }]
    };
    Body {
        system_instruction: request
            .system
            .as_deref()
            .filter(|text| !text.is_empty())
            .map(|text| Instruction {
                parts: [TextPart { text }],
            }),
        contents: request
            .messages
            .iter()
            .filter_map(|message| content(message, &names))
            .collect(),
        tools,
        generation_config: GenerationConfig {
            max_output_tokens: request.options.max_tokens.or(config.default_max_tokens),
            temperature: request.options.temperature,
            stop_sequences: &request.options.stop_sequences,
            thinking_config: config.include_thoughts.then_some(ThinkingConfig {
                include_thoughts: true,
                thinking_budget: config.thinking_budget,
            }),
        },
    }
}

fn declaration(spec: &ToolSpec) -> Declaration<'_> {
    Declaration {
        name: &spec.name,
        description: &spec.description,
        parameters: &spec.input_schema,
    }
}

fn part(kind: PartKind<'_>) -> Part<'_> {
    Part {
        kind,
        thought_signature: None,
    }
}

/// A message, or `None` when nothing in it can be sent.
fn content<'a>(message: &'a Message, names: &HashMap<&str, &'a str>) -> Option<Content<'a>> {
    let (role, parts): (_, Vec<_>) = match message.role {
        // Function responses come first in the user turn that answers the calls.
        Role::User => {
            let results = message
                .content
                .iter()
                .filter(|block| matches!(block, ContentBlock::ToolResult { .. }))
                .flat_map(|block| user_parts(block, names));
            let others = message
                .content
                .iter()
                .filter(|block| !matches!(block, ContentBlock::ToolResult { .. }))
                .flat_map(|block| user_parts(block, names));
            ("user", results.chain(others).collect())
        }
        Role::Assistant => ("model", message.content.iter().filter_map(assistant_part).collect()),
    };
    (!parts.is_empty()).then_some(Content { role, parts })
}

fn user_parts<'a>(block: &'a ContentBlock, names: &HashMap<&str, &'a str>) -> Vec<Part<'a>> {
    match block {
        ContentBlock::Text { text } if !text.is_empty() => vec![part(PartKind::Text { text })],
        ContentBlock::Image { source } => inline(source).into_iter().collect(),
        ContentBlock::ToolResult {
            tool_use_id,
            content,
            is_error,
        } => {
            let text: Vec<&str> = content
                .iter()
                .filter_map(|c| match c {
                    ToolResultContent::Text { text } => Some(text.as_str()),
                    _ => None,
                })
                .collect();
            let key = if *is_error { "error" } else { "output" };
            let name = names.get(tool_use_id.as_str()).copied().unwrap_or("tool");
            let mut parts = vec![part(PartKind::Response {
                function_response: Response {
                    name,
                    response: json!({ key: text.join("\n") }),
                },
            })];
            // Images of a tool result go next to its response: the response itself only holds JSON.
            for image in content {
                if let ToolResultContent::Image { source } = image {
                    parts.extend(inline(source));
                }
            }
            parts
        }
        _ => Vec::new(),
    }
}

/// Only base64 images can be sent: Gemini does not fetch arbitrary URLs.
fn inline(source: &ImageSource) -> Option<Part<'_>> {
    match source {
        ImageSource::Base64 { media_type, data } => Some(part(PartKind::Inline {
            inline_data: Inline {
                mime_type: media_type,
                data,
            },
        })),
        _ => None,
    }
}

fn assistant_part(block: &ContentBlock) -> Option<Part<'_>> {
    match block {
        ContentBlock::Text { text } if !text.is_empty() => Some(part(PartKind::Text { text })),
        ContentBlock::ToolUse {
            name,
            input,
            provider_data,
            ..
        } => Some(Part {
            kind: PartKind::Call {
                function_call: Call { name, args: input },
            },
            thought_signature: provider_data
                .as_ref()
                .and_then(|data| data.get("thought_signature"))
                .and_then(Value::as_str),
        }),
        // Thought summaries are not sent back: only the signature of a function call is needed.
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};
    use seshat_core_types::{ContentBlock, Message, Role, ToolResultContent, ToolSpec, ToolUseId};

    use super::body;
    use crate::gemini::GeminiConfig;
    use crate::{ModelOptions, ModelRequest};

    fn encoded(request: &ModelRequest) -> Value {
        let config = GeminiConfig::new("http://x", "m");
        serde_json::to_value(body(&config, request)).unwrap()
    }

    #[test]
    fn system_tools_and_options() {
        let options = ModelOptions {
            max_tokens: Some(100),
            temperature: Some(0.5),
            ..ModelOptions::default()
        };
        let request = ModelRequest::new(vec![Message::user("hi")])
            .with_system("be brief")
            .with_tools(vec![ToolSpec::new(
                "read",
                "reads",
                json!({"type": "object", "additionalProperties": false}),
            )])
            .with_options(options);
        let wire = encoded(&request);
        assert_eq!(wire["systemInstruction"]["parts"][0]["text"], "be brief");
        assert_eq!(wire["contents"][0]["role"], "user");
        assert_eq!(wire["contents"][0]["parts"][0]["text"], "hi");
        assert_eq!(wire["tools"][0]["functionDeclarations"][0]["name"], "read");
        assert_eq!(
            wire["tools"][0]["functionDeclarations"][0]["parametersJsonSchema"]["additionalProperties"],
            false
        );
        assert_eq!(wire["generationConfig"]["maxOutputTokens"], 100);
    }

    #[test]
    fn a_tool_round_trip_names_the_function_and_keeps_the_signature() {
        let call = Message::new(
            Role::Assistant,
            vec![
                ContentBlock::text("let me look"),
                ContentBlock::ToolUse {
                    id: ToolUseId::new("call_1"),
                    name: "read".into(),
                    input: json!({"path": "a"}),
                    provider_data: Some(json!({"thought_signature": "sig"})),
                },
            ],
        );
        let result = Message::new(
            Role::User,
            vec![ContentBlock::ToolResult {
                tool_use_id: ToolUseId::new("call_1"),
                content: vec![ToolResultContent::Text { text: "data".into() }],
                is_error: false,
            }],
        );
        let wire = encoded(&ModelRequest::new(vec![Message::user("go"), call, result]));
        let model = &wire["contents"][1];
        assert_eq!(model["role"], "model");
        assert_eq!(model["parts"][1]["functionCall"]["name"], "read");
        assert_eq!(model["parts"][1]["thoughtSignature"], "sig");
        let answer = &wire["contents"][2];
        assert_eq!(answer["role"], "user");
        assert_eq!(answer["parts"][0]["functionResponse"]["name"], "read");
        assert_eq!(answer["parts"][0]["functionResponse"]["response"]["output"], "data");
    }

    #[test]
    fn thoughts_are_not_sent_back() {
        let thinking = Message::new(
            Role::Assistant,
            vec![ContentBlock::Thinking {
                thinking: "hmm".into(),
                provider_data: None,
            }],
        );
        let wire = encoded(&ModelRequest::new(vec![Message::user("a"), thinking]));
        assert_eq!(wire["contents"].as_array().unwrap().len(), 1);
    }
}
