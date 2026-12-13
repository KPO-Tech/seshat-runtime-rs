//! Generate-content stream chunks in, [`Event`]s out.

use serde::Deserialize;
use serde_json::{Value, json};
use seshat_core_types::{ContentBlock, Error, ErrorKind, Event, Message, Role, StopReason, ToolUseId, Usage};

use crate::http::{Decoder, stream_error};

#[derive(Deserialize)]
struct Chunk {
    #[serde(default)]
    candidates: Vec<Candidate>,
    #[serde(rename = "usageMetadata")]
    usage: Option<WireUsage>,
    #[serde(rename = "promptFeedback")]
    feedback: Option<Feedback>,
    error: Option<Value>,
}

#[derive(Deserialize)]
struct Candidate {
    content: Option<WireContent>,
    #[serde(rename = "finishReason")]
    finish_reason: Option<String>,
}

#[derive(Deserialize)]
struct WireContent {
    #[serde(default)]
    parts: Vec<WirePart>,
}

#[derive(Deserialize)]
struct WirePart {
    text: Option<String>,
    #[serde(default)]
    thought: bool,
    #[serde(rename = "thoughtSignature")]
    signature: Option<String>,
    #[serde(rename = "functionCall")]
    call: Option<WireCall>,
}

#[derive(Deserialize)]
struct WireCall {
    name: String,
    #[serde(default)]
    args: Value,
    id: Option<String>,
}

#[derive(Deserialize)]
struct Feedback {
    #[serde(rename = "blockReason")]
    block_reason: Option<String>,
}

#[derive(Clone, Copy, Deserialize)]
struct WireUsage {
    #[serde(rename = "promptTokenCount")]
    prompt: Option<u64>,
    #[serde(rename = "candidatesTokenCount")]
    candidates: Option<u64>,
    #[serde(rename = "thoughtsTokenCount")]
    thoughts: Option<u64>,
    #[serde(rename = "cachedContentTokenCount")]
    cached: Option<u64>,
}

#[derive(Debug)]
enum Open {
    Text(String),
    Thinking(String),
    Tool {
        id: String,
        name: String,
        input: Value,
        signature: Option<String>,
    },
}

/// Turns the chunks of one stream into [`Event`]s, and assembles the final message.
#[derive(Debug, Default)]
pub(crate) struct EventDecoder {
    blocks: Vec<Open>,
    usage: Usage,
    finish_reason: Option<String>,
    block_reason: Option<String>,
    calls: u32,
    seen: bool,
}

impl EventDecoder {
    fn part(&mut self, part: WirePart, out: &mut Vec<Event>) {
        if let Some(call) = part.call {
            self.calls += 1;
            let id = call.id.unwrap_or_else(|| format!("call_{}", self.calls));
            let input = if call.args.is_null() { json!({}) } else { call.args };
            // Gemini sends a call whole: started, its arguments and ready arrive together.
            out.push(Event::ToolCallStarted {
                id: ToolUseId::new(id.clone()),
                name: call.name.clone(),
            });
            out.push(Event::ToolCallInputDelta {
                id: ToolUseId::new(id.clone()),
                json: input.to_string(),
            });
            out.push(Event::ToolCallReady {
                id: ToolUseId::new(id.clone()),
                name: call.name.clone(),
                input: input.clone(),
            });
            self.blocks.push(Open::Tool {
                id,
                name: call.name,
                input,
                signature: part.signature,
            });
            return;
        }
        let Some(text) = part.text.filter(|t| !t.is_empty()) else {
            return;
        };
        if part.thought {
            out.push(Event::ThinkingDelta { thinking: text.clone() });
            match self.blocks.last_mut() {
                Some(Open::Thinking(open)) => open.push_str(&text),
                _ => self.blocks.push(Open::Thinking(text)),
            }
        } else {
            out.push(Event::TextDelta { text: text.clone() });
            match self.blocks.last_mut() {
                Some(Open::Text(open)) => open.push_str(&text),
                _ => self.blocks.push(Open::Text(text)),
            }
        }
    }

    fn stop_reason(&self) -> StopReason {
        let tool = self.blocks.iter().any(|b| matches!(b, Open::Tool { .. }));
        match self.finish_reason.as_deref() {
            Some("MAX_TOKENS") => StopReason::MaxTokens,
            Some("SAFETY" | "RECITATION" | "BLOCKLIST" | "PROHIBITED_CONTENT" | "SPII" | "IMAGE_SAFETY") => {
                StopReason::Refusal
            }
            _ if self.block_reason.is_some() && self.blocks.is_empty() => StopReason::Refusal,
            _ if tool => StopReason::ToolUse,
            _ => StopReason::EndTurn,
        }
    }
}

impl Decoder for EventDecoder {
    fn push(&mut self, payload: &str, out: &mut Vec<Event>) -> seshat_core_types::Result<bool> {
        let chunk: Chunk = serde_json::from_str(payload).map_err(|error| {
            Error::new(ErrorKind::Provider, "the stream sent a chunk that could not be read").with_source(error)
        })?;
        if let Some(error) = chunk.error {
            return Err(stream_error(&error));
        }
        self.seen = true;
        if let Some(reason) = chunk.feedback.and_then(|f| f.block_reason) {
            self.block_reason = Some(reason);
        }
        if let Some(candidate) = chunk.candidates.into_iter().next() {
            if let Some(content) = candidate.content {
                for part in content.parts {
                    self.part(part, out);
                }
            }
            if candidate.finish_reason.is_some() {
                self.finish_reason = candidate.finish_reason;
            }
        }
        if let Some(usage) = chunk.usage {
            let cached = usage.cached.unwrap_or(0);
            self.usage = Usage {
                input_tokens: usage.prompt.unwrap_or(0).saturating_sub(cached),
                output_tokens: usage.candidates.unwrap_or(0) + usage.thoughts.unwrap_or(0),
                cache_read_tokens: cached,
                cache_write_tokens: 0,
            };
        }
        Ok(false)
    }

    // The stream has no end marker: the message is finished when the body ends.
    fn finish(&mut self, _saw_done: bool, out: &mut Vec<Event>) -> seshat_core_types::Result<()> {
        if !self.seen {
            return Err(Error::new(
                ErrorKind::Unavailable,
                "the stream ended before the answer was finished",
            ));
        }
        let stop_reason = self.stop_reason();
        let content = std::mem::take(&mut self.blocks)
            .into_iter()
            .map(|block| match block {
                Open::Text(text) => ContentBlock::text(text),
                Open::Thinking(thinking) => ContentBlock::Thinking {
                    thinking,
                    provider_data: None,
                },
                Open::Tool {
                    id,
                    name,
                    input,
                    signature,
                } => ContentBlock::ToolUse {
                    id: ToolUseId::new(id),
                    name,
                    input,
                    provider_data: signature.map(|s| json!({ "thought_signature": s })),
                },
            })
            .collect();
        out.push(Event::MessageFinished {
            message: Message::new(Role::Assistant, content),
            stop_reason,
            usage: self.usage,
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use seshat_core_types::{ContentBlock, ErrorKind, Event, StopReason};

    use super::EventDecoder;
    use crate::http::decode_all;

    const TEXT: &str = "data: {\"candidates\":[{\"content\":{\"role\":\"model\",\"parts\":[{\"text\":\"think\",\"thought\":true}]}}]}\r\n\r\n\
data: {\"candidates\":[{\"content\":{\"role\":\"model\",\"parts\":[{\"text\":\"Hel\"}]}}]}\r\n\r\n\
data: {\"candidates\":[{\"content\":{\"role\":\"model\",\"parts\":[{\"text\":\"lo\"}]},\"finishReason\":\"STOP\"}],\"usageMetadata\":{\"promptTokenCount\":10,\"candidatesTokenCount\":3,\"thoughtsTokenCount\":2,\"cachedContentTokenCount\":4}}\r\n\r\n";

    const CALL: &str = "data: {\"candidates\":[{\"content\":{\"role\":\"model\",\"parts\":[{\"functionCall\":{\"name\":\"read\",\"args\":{\"path\":\"a\"}},\"thoughtSignature\":\"sig\"}]},\"finishReason\":\"STOP\"}]}\r\n\r\n";

    #[test]
    fn text_thoughts_and_usage() {
        for piece in [3, 1000] {
            let events = decode_all(EventDecoder::default(), TEXT, piece).unwrap();
            let texts: Vec<_> = events
                .iter()
                .filter_map(|e| match e {
                    Event::TextDelta { text } => Some(text.as_str()),
                    _ => None,
                })
                .collect();
            assert_eq!(texts, ["Hel", "lo"]);
            match events.last() {
                Some(Event::MessageFinished {
                    message,
                    stop_reason,
                    usage,
                }) => {
                    assert_eq!(message.text(), "Hello");
                    assert!(matches!(message.content[0], ContentBlock::Thinking { .. }));
                    assert_eq!(*stop_reason, StopReason::EndTurn);
                    assert_eq!(
                        (usage.input_tokens, usage.output_tokens, usage.cache_read_tokens),
                        (6, 5, 4)
                    );
                }
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn a_function_call_keeps_its_signature_and_stops_for_tools() {
        let events = decode_all(EventDecoder::default(), CALL, 1000).unwrap();
        assert!(matches!(events[0], Event::ToolCallStarted { .. }));
        assert!(matches!(events[2], Event::ToolCallReady { .. }));
        match events.last() {
            Some(Event::MessageFinished {
                message, stop_reason, ..
            }) => {
                assert_eq!(*stop_reason, StopReason::ToolUse);
                match &message.content[0] {
                    ContentBlock::ToolUse {
                        input, provider_data, ..
                    } => {
                        assert_eq!(input, &json!({"path": "a"}));
                        assert_eq!(provider_data.as_ref().unwrap()["thought_signature"], "sig");
                    }
                    other => panic!("{other:?}"),
                }
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn an_error_chunk_and_an_empty_stream_fail() {
        let error = "data: {\"error\":{\"code\":429,\"message\":\"quota\",\"status\":\"RESOURCE_EXHAUSTED\"}}\r\n\r\n";
        assert!(decode_all(EventDecoder::default(), error, 100).is_err());
        let empty = decode_all(EventDecoder::default(), "", 100);
        // A stream that ends with nothing was cut: a passing error, the call may be made again.
        assert_eq!(empty.unwrap_err().kind(), ErrorKind::Unavailable);
    }

    #[test]
    fn a_blocked_prompt_is_a_refusal() {
        let blocked = "data: {\"promptFeedback\":{\"blockReason\":\"SAFETY\"}}\r\n\r\n";
        let events = decode_all(EventDecoder::default(), blocked, 100).unwrap();
        assert!(matches!(
            events.last(),
            Some(Event::MessageFinished {
                stop_reason: StopReason::Refusal,
                ..
            })
        ));
    }
}
