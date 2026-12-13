//! Chat Completions stream chunks in, [`Event`]s out.

use serde::Deserialize;
use serde_json::Value;
use seshat_core_types::{ContentBlock, Error, ErrorKind, Event, Message, Role, StopReason, ToolUseId, Usage};

use crate::http::{Decoder, parse_arguments, stream_error};

#[derive(Deserialize)]
struct Chunk {
    #[serde(default)]
    choices: Vec<Choice>,
    usage: Option<WireUsage>,
    error: Option<Value>,
}

#[derive(Deserialize)]
struct Choice {
    #[serde(default)]
    index: u32,
    #[serde(default)]
    delta: Delta,
    finish_reason: Option<String>,
}

#[derive(Default, Deserialize)]
struct Delta {
    content: Option<String>,
    // Where OpenAI-compatible servers put reasoning: `reasoning_content` (DeepSeek, GLM, Qwen), `reasoning`
    // (OpenRouter, vLLM).
    reasoning_content: Option<String>,
    reasoning: Option<String>,
    #[serde(default)]
    tool_calls: Vec<ToolCallDelta>,
}

#[derive(Deserialize)]
struct ToolCallDelta {
    #[serde(default)]
    index: u32,
    id: Option<String>,
    #[serde(default)]
    function: FunctionDelta,
}

#[derive(Default, Deserialize)]
struct FunctionDelta {
    name: Option<String>,
    arguments: Option<String>,
}

#[derive(Deserialize)]
struct WireUsage {
    #[serde(default)]
    prompt_tokens: u64,
    #[serde(default)]
    completion_tokens: u64,
    prompt_tokens_details: Option<PromptDetails>,
}

#[derive(Deserialize)]
struct PromptDetails {
    cached_tokens: Option<u64>,
}

#[derive(Debug, Default)]
struct ToolCall {
    index: u32,
    id: String,
    name: String,
    arguments: String,
    started: bool,
}

/// Turns the payloads of one stream into events, and assembles the final message.
#[derive(Debug, Default)]
pub(crate) struct ChunkDecoder {
    /// Cuts `<think>` spans out of the text, for servers that put reasoning there.
    think: crate::think::ThinkSplitter,
    text: String,
    thinking: String,
    tool_calls: Vec<ToolCall>,
    finish_reason: Option<String>,
    usage: Usage,
}

impl ChunkDecoder {
    /// Decodes one `data:` payload, appending its events to `out`.
    fn push_payload(&mut self, payload: &str, out: &mut Vec<Event>) -> seshat_core_types::Result<()> {
        let chunk: Chunk = serde_json::from_str(payload).map_err(|error| {
            Error::new(ErrorKind::Provider, "the stream sent a payload that is not valid JSON").with_source(error)
        })?;
        if let Some(error) = chunk.error {
            return Err(stream_error(&error));
        }
        if let Some(usage) = chunk.usage {
            let cached = usage
                .prompt_tokens_details
                .and_then(|details| details.cached_tokens)
                .unwrap_or(0);
            // Servers that report usage on several chunks report running totals: the last one counts.
            self.usage = Usage {
                input_tokens: usage.prompt_tokens.saturating_sub(cached),
                output_tokens: usage.completion_tokens,
                cache_read_tokens: cached,
                cache_write_tokens: 0,
            };
        }
        for choice in chunk.choices.into_iter().filter(|choice| choice.index == 0) {
            self.push_delta(choice.delta, out);
            if let Some(reason) = choice.finish_reason.filter(|reason| !reason.is_empty()) {
                self.finish_reason = Some(reason);
            }
        }
        Ok(())
    }

    fn push_delta(&mut self, delta: Delta, out: &mut Vec<Event>) {
        if let Some(thinking) = delta
            .reasoning_content
            .or(delta.reasoning)
            .filter(|text| !text.is_empty())
        {
            self.thinking.push_str(&thinking);
            out.push(Event::ThinkingDelta { thinking });
        }
        if let Some(text) = delta.content.filter(|text| !text.is_empty()) {
            let pieces = self.think.feed(&text);
            self.emit(pieces, out);
        }
        for part in delta.tool_calls {
            self.push_tool_call(part, out);
        }
    }

    /// Shows pieces of text and of inline reasoning, and keeps them for the finished message.
    fn emit(&mut self, pieces: Vec<(bool, String)>, out: &mut Vec<Event>) {
        for (reasoning, text) in pieces {
            if reasoning {
                self.thinking.push_str(&text);
                out.push(Event::ThinkingDelta { thinking: text });
            } else {
                self.text.push_str(&text);
                out.push(Event::TextDelta { text });
            }
        }
    }

    fn push_tool_call(&mut self, part: ToolCallDelta, out: &mut Vec<Event>) {
        let position = if let Some(position) = self.tool_calls.iter().position(|call| call.index == part.index) {
            position
        } else {
            self.tool_calls.push(ToolCall {
                index: part.index,
                ..ToolCall::default()
            });
            self.tool_calls.len() - 1
        };
        let call = &mut self.tool_calls[position];
        if let Some(id) = part.id.filter(|id| !id.is_empty()) {
            call.id = id;
        }
        if let Some(name) = part.function.name.filter(|name| !name.is_empty()) {
            call.name.push_str(&name);
        }
        let fragment = part.function.arguments.filter(|fragment| !fragment.is_empty());
        if let Some(fragment) = &fragment {
            call.arguments.push_str(fragment);
        }
        if call.started {
            if let Some(json) = fragment {
                out.push(Event::ToolCallInputDelta {
                    id: ToolUseId::new(call.id.clone()),
                    json,
                });
            }
        } else if !call.id.is_empty() && !call.name.is_empty() {
            start(call, out);
        }
    }

    /// The stream ended, with `[DONE]` or not. Appends the ready tool calls and the finished message to `out`.
    ///
    /// # Errors
    ///
    /// A provider error when the stream ended with neither `[DONE]` nor a finish reason: it was cut.
    fn finish_message(&mut self, saw_done: bool, out: &mut Vec<Event>) -> seshat_core_types::Result<()> {
        if !saw_done && self.finish_reason.is_none() {
            return Err(Error::new(
                ErrorKind::Unavailable,
                "the stream ended before the answer was finished",
            ));
        }
        let held = self.think.finish();
        self.emit(held, out);
        let mut content = Vec::with_capacity(self.tool_calls.len() + 2);
        if !self.thinking.is_empty() {
            content.push(ContentBlock::Thinking {
                thinking: std::mem::take(&mut self.thinking),
                provider_data: None,
            });
        }
        if !self.text.is_empty() {
            content.push(ContentBlock::text(std::mem::take(&mut self.text)));
        }
        let has_tool_calls = !self.tool_calls.is_empty();
        for mut call in std::mem::take(&mut self.tool_calls) {
            if call.id.is_empty() {
                // Some servers never send an id: one is made from the index, unique within the message.
                call.id = format!("call_{}", call.index);
            }
            if !call.started {
                start(&mut call, out);
            }
            let input = parse_arguments(&call.arguments);
            let id = ToolUseId::new(call.id);
            out.push(Event::ToolCallReady {
                id: id.clone(),
                name: call.name.clone(),
                input: input.clone(),
            });
            content.push(ContentBlock::ToolUse {
                id,
                name: call.name,
                input,
                provider_data: None,
            });
        }
        let stop_reason = match self.finish_reason.as_deref() {
            Some("length") => StopReason::MaxTokens,
            _ if has_tool_calls => StopReason::ToolUse,
            Some("content_filter") => StopReason::Refusal,
            _ => StopReason::EndTurn,
        };
        out.push(Event::MessageFinished {
            message: Message::new(Role::Assistant, content),
            stop_reason,
            usage: self.usage,
        });
        Ok(())
    }
}

impl Decoder for ChunkDecoder {
    fn push(&mut self, payload: &str, out: &mut Vec<Event>) -> seshat_core_types::Result<bool> {
        // The message ends with `[DONE]` or the end of the body, never inside a payload.
        self.push_payload(payload, out).map(|()| false)
    }

    fn finish(&mut self, saw_done: bool, out: &mut Vec<Event>) -> seshat_core_types::Result<()> {
        self.finish_message(saw_done, out)
    }
}

/// Emits `ToolCallStarted`, then the arguments that arrived before the call could start.
fn start(call: &mut ToolCall, out: &mut Vec<Event>) {
    call.started = true;
    let id = ToolUseId::new(call.id.clone());
    out.push(Event::ToolCallStarted {
        id: id.clone(),
        name: call.name.clone(),
    });
    if !call.arguments.is_empty() {
        out.push(Event::ToolCallInputDelta {
            id,
            json: call.arguments.clone(),
        });
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use seshat_core_types::{ContentBlock, ErrorKind, Event, StopReason, Usage};

    use super::ChunkDecoder;
    use crate::http::decode_all;

    fn decode(stream: &str, piece: usize) -> seshat_core_types::Result<Vec<Event>> {
        decode_all(ChunkDecoder::default(), stream, piece)
    }

    fn finished(events: &[Event]) -> (&seshat_core_types::Message, StopReason, Usage) {
        match events.last() {
            Some(Event::MessageFinished {
                message,
                stop_reason,
                usage,
            }) => (message, *stop_reason, *usage),
            other => panic!("expected a finished message last, got {other:?}"),
        }
    }

    const GLM_TOOL_CALL: &str = include_str!("../../tests/fixtures/openai/glm_tool_call.sse");
    const TEXT_WITH_REASONING: &str = include_str!("../../tests/fixtures/openai/text_with_reasoning.sse");
    const PARALLEL_TOOL_CALLS: &str = include_str!("../../tests/fixtures/openai/parallel_tool_calls.sse");

    #[test]
    fn reasoning_written_inline_between_think_tags_is_shown_and_kept_as_thinking() {
        // A local reasoning model with no field of its own for it: the tags arrive in the text, split anywhere.
        let stream = "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"<thi\"}}]}\n\n\
                      data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"nk>The user greets.</th\"}}]}\n\n\
                      data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"ink>Hello there\"}}]}\n\n\
                      data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n\
                      data: [DONE]\n\n";
        for piece in [stream.len(), 7, 1] {
            let events = decode(stream, piece).unwrap();
            let thinking: String = events
                .iter()
                .filter_map(|e| match e {
                    Event::ThinkingDelta { thinking } => Some(thinking.as_str()),
                    _ => None,
                })
                .collect();
            let text: String = events
                .iter()
                .filter_map(|e| match e {
                    Event::TextDelta { text } => Some(text.as_str()),
                    _ => None,
                })
                .collect();
            assert_eq!(
                (thinking.as_str(), text.as_str()),
                ("The user greets.", "Hello there"),
                "piece {piece}"
            );
            let (message, _, _) = finished(&events);
            assert!(
                matches!(&message.content[0], ContentBlock::Thinking { thinking, .. } if thinking == "The user greets.")
            );
            assert_eq!(
                message.text(),
                "Hello there",
                "the finished message holds the answer, not the tags"
            );
        }
    }

    #[test]
    fn recorded_glm_tool_call() {
        let events = decode(GLM_TOOL_CALL, GLM_TOOL_CALL.len()).unwrap();
        assert_eq!(
            events[0],
            Event::ToolCallStarted {
                id: "call_4c3425c1f5fd4e89991b1e0b".into(),
                name: "write_file".into()
            }
        );
        let streamed: String = events
            .iter()
            .filter_map(|event| match event {
                Event::ToolCallInputDelta { json, .. } => Some(json.as_str()),
                _ => None,
            })
            .collect();
        let input = json!({"path": "a.txt", "content": "hello world"});
        assert_eq!(serde_json::from_str::<serde_json::Value>(&streamed).unwrap(), input);
        assert!(events.contains(&Event::ToolCallReady {
            id: "call_4c3425c1f5fd4e89991b1e0b".into(),
            name: "write_file".into(),
            input: input.clone(),
        }));
        let (message, stop_reason, usage) = finished(&events);
        assert_eq!(stop_reason, StopReason::ToolUse);
        assert_eq!(
            usage,
            Usage {
                input_tokens: 169,
                output_tokens: 19,
                ..Usage::default()
            }
        );
        assert_eq!(message.tool_uses().next().map(|call| call.input), Some(&input));
        assert!(
            !events.iter().any(|event| matches!(event, Event::TextDelta { .. })),
            "empty contents are skipped"
        );
    }

    #[test]
    fn every_split_of_every_fixture_decodes_the_same() {
        for fixture in [GLM_TOOL_CALL, TEXT_WITH_REASONING, PARALLEL_TOOL_CALLS] {
            let whole = decode(fixture, fixture.len()).unwrap();
            for piece in [1, 2, 3, 7, 64] {
                assert_eq!(decode(fixture, piece).unwrap(), whole, "split every {piece} bytes");
            }
        }
    }

    #[test]
    fn text_with_reasoning_and_cached_usage() {
        let events = decode(TEXT_WITH_REASONING, 5).unwrap();
        let (message, stop_reason, usage) = finished(&events);
        assert_eq!(stop_reason, StopReason::EndTurn);
        assert_eq!(
            message.content,
            [
                ContentBlock::Thinking {
                    thinking: "The user greets.".into(),
                    provider_data: None
                },
                ContentBlock::text("Hello, caf\u{e9}!"),
            ]
        );
        assert_eq!(
            usage,
            Usage {
                input_tokens: 20,
                output_tokens: 9,
                cache_read_tokens: 80,
                cache_write_tokens: 0
            }
        );
        assert!(matches!(&events[0], Event::ThinkingDelta { .. }));
    }

    #[test]
    fn parallel_tool_calls_keep_their_order_and_stop_says_tool_use() {
        let events = decode(PARALLEL_TOOL_CALLS, PARALLEL_TOOL_CALLS.len()).unwrap();
        let (message, stop_reason, _) = finished(&events);
        // The server said "stop" with tool calls: it is still a tool use.
        assert_eq!(stop_reason, StopReason::ToolUse);
        let calls: Vec<_> = message
            .tool_uses()
            .map(|call| (call.id.as_str(), call.name, call.input.clone()))
            .collect();
        assert_eq!(
            calls,
            [
                ("call_a", "list", json!({"path": "."})),
                ("call_1", "read_file", json!({})),
                ("call_2", "broken", json!("{\"path\": ")),
            ]
        );
    }

    #[test]
    fn length_gives_max_tokens() {
        let stream = "data: {\"choices\":[{\"delta\":{\"content\":\"cut\"},\"finish_reason\":\"length\"}]}\n\n";
        let events = decode(stream, 4).unwrap();
        let (_, stop_reason, _) = finished(&events);
        assert_eq!(stop_reason, StopReason::MaxTokens);
    }

    #[test]
    fn content_filter_gives_refusal() {
        let stream = "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"content_filter\"}]}\ndata: [DONE]\n";
        let events = decode(stream, 4).unwrap();
        let (_, stop_reason, _) = finished(&events);
        assert_eq!(stop_reason, StopReason::Refusal);
    }

    #[test]
    fn a_cut_stream_is_a_passing_error() {
        let stream = "data: {\"choices\":[{\"delta\":{\"content\":\"Hel\"}}]}\n\n";
        assert_eq!(decode(stream, 4).unwrap_err().kind(), ErrorKind::Unavailable);
    }

    #[test]
    fn a_payload_that_is_not_json_is_a_provider_error() {
        let stream = "data: {\"choices\":[{\"delta\":{\"content\":\"a\"}}]}\n\ndata: {not json\n\ndata: [DONE]\n";
        let error = decode(stream, 3).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Provider);
        assert!(std::error::Error::source(&error).is_some());
    }

    #[test]
    fn an_error_chunk_is_a_classified_error_with_its_message() {
        for (payload, message, kind) in [
            (
                r#"{"error":{"message":"overloaded","type":"server_error"}}"#,
                "overloaded",
                ErrorKind::Unavailable,
            ),
            (
                r#"{"error":{"message":"too long","code":"context_length_exceeded"}}"#,
                "too long",
                ErrorKind::ContextTooLong,
            ),
            (r#"{"error":"bad key"}"#, "bad key", ErrorKind::Provider),
            (r#"{"error":{"code":42}}"#, r#"{"code":42}"#, ErrorKind::Provider),
        ] {
            let error = decode(&format!("data: {payload}\n\n"), 8).unwrap_err();
            assert_eq!(error.kind(), kind, "{payload}");
            assert_eq!(error.message(), message);
        }
    }

    #[test]
    fn done_without_finish_reason_ends_the_turn() {
        let stream = "data: {\"choices\":[{\"delta\":{\"content\":\"ok\"}}]}\n\ndata: [DONE]\n\n";
        let events = decode(stream, 6).unwrap();
        let (message, stop_reason, _) = finished(&events);
        assert_eq!(message.text(), "ok");
        assert_eq!(stop_reason, StopReason::EndTurn);
    }
}
