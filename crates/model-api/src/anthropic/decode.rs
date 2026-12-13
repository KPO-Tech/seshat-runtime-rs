//! Messages API stream events in, [`Event`]s out.

use serde::Deserialize;
use serde_json::{Value, json};
use seshat_core_types::{ContentBlock, Error, ErrorKind, Event, Message, Role, StopReason, ToolUseId, Usage};

use crate::http::{Decoder, parse_arguments, stream_error};

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum StreamEvent {
    MessageStart {
        message: MessageStart,
    },
    ContentBlockStart {
        index: u32,
        content_block: StartBlock,
    },
    ContentBlockDelta {
        index: u32,
        delta: BlockDelta,
    },
    ContentBlockStop {
        index: u32,
    },
    MessageDelta {
        #[serde(default)]
        delta: MessageDelta,
        usage: Option<WireUsage>,
    },
    MessageStop,
    Error {
        error: Value,
    },
    // `ping`, and event types added later.
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct MessageStart {
    usage: Option<WireUsage>,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum StartBlock {
    Text {
        #[serde(default)]
        text: String,
    },
    ToolUse {
        id: String,
        name: String,
    },
    Thinking {
        #[serde(default)]
        thinking: String,
        #[serde(default)]
        signature: String,
    },
    RedactedThinking {
        data: String,
    },
    // Server-side tools and blocks this decoder does not know: not part of the message it assembles.
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum BlockDelta {
    TextDelta {
        text: String,
    },
    InputJsonDelta {
        partial_json: String,
    },
    ThinkingDelta {
        thinking: String,
    },
    SignatureDelta {
        signature: String,
    },
    #[serde(other)]
    Other,
}

#[derive(Default, Deserialize)]
struct MessageDelta {
    stop_reason: Option<String>,
}

#[derive(Clone, Copy, Deserialize)]
struct WireUsage {
    #[serde(rename = "input_tokens")]
    input: Option<u64>,
    #[serde(rename = "output_tokens")]
    output: Option<u64>,
    #[serde(rename = "cache_creation_input_tokens")]
    cache_write: Option<u64>,
    #[serde(rename = "cache_read_input_tokens")]
    cache_read: Option<u64>,
}

#[derive(Debug)]
enum Open {
    Text(String),
    Tool {
        id: String,
        name: String,
        json: String,
        input: Option<Value>,
    },
    Thinking {
        thinking: String,
        signature: String,
    },
    Redacted(String),
}

/// Turns the events of one stream into [`Event`]s, and assembles the final message.
#[derive(Debug, Default)]
pub(crate) struct EventDecoder {
    blocks: Vec<(u32, Open)>,
    usage: Usage,
    stop_reason: Option<String>,
}

impl EventDecoder {
    fn block(&mut self, index: u32) -> Option<&mut Open> {
        self.blocks
            .iter_mut()
            .find(|(at, _)| *at == index)
            .map(|(_, block)| block)
    }

    fn update_usage(&mut self, usage: WireUsage) {
        // `message_start` gives the input, `message_delta` the running output; each field is kept once given.
        let current = &mut self.usage;
        current.input_tokens = usage.input.unwrap_or(current.input_tokens);
        current.output_tokens = usage.output.unwrap_or(current.output_tokens);
        current.cache_write_tokens = usage.cache_write.unwrap_or(current.cache_write_tokens);
        current.cache_read_tokens = usage.cache_read.unwrap_or(current.cache_read_tokens);
    }

    fn start(&mut self, index: u32, block: StartBlock, out: &mut Vec<Event>) {
        let open = match block {
            StartBlock::Text { text } => {
                if !text.is_empty() {
                    out.push(Event::TextDelta { text: text.clone() });
                }
                Open::Text(text)
            }
            StartBlock::ToolUse { id, name } => {
                out.push(Event::ToolCallStarted {
                    id: ToolUseId::new(id.clone()),
                    name: name.clone(),
                });
                Open::Tool {
                    id,
                    name,
                    json: String::new(),
                    input: None,
                }
            }
            StartBlock::Thinking { thinking, signature } => {
                if !thinking.is_empty() {
                    out.push(Event::ThinkingDelta {
                        thinking: thinking.clone(),
                    });
                }
                Open::Thinking { thinking, signature }
            }
            StartBlock::RedactedThinking { data } => Open::Redacted(data),
            StartBlock::Other => return,
        };
        self.blocks.push((index, open));
    }

    fn delta(&mut self, index: u32, delta: BlockDelta, out: &mut Vec<Event>) {
        let Some(block) = self.block(index) else { return };
        match (block, delta) {
            (Open::Text(text), BlockDelta::TextDelta { text: piece }) if !piece.is_empty() => {
                text.push_str(&piece);
                out.push(Event::TextDelta { text: piece });
            }
            (Open::Tool { id, json, .. }, BlockDelta::InputJsonDelta { partial_json }) if !partial_json.is_empty() => {
                json.push_str(&partial_json);
                out.push(Event::ToolCallInputDelta {
                    id: ToolUseId::new(id.clone()),
                    json: partial_json,
                });
            }
            (Open::Thinking { thinking, .. }, BlockDelta::ThinkingDelta { thinking: piece }) if !piece.is_empty() => {
                thinking.push_str(&piece);
                out.push(Event::ThinkingDelta { thinking: piece });
            }
            (Open::Thinking { signature, .. }, BlockDelta::SignatureDelta { signature: piece }) => {
                signature.push_str(&piece);
            }
            _ => {}
        }
    }

    fn stop(&mut self, index: u32, out: &mut Vec<Event>) {
        if let Some(Open::Tool { id, name, json, input }) = self.block(index) {
            let parsed = parse_arguments(json);
            out.push(Event::ToolCallReady {
                id: ToolUseId::new(id.clone()),
                name: name.clone(),
                input: parsed.clone(),
            });
            *input = Some(parsed);
        }
    }

    fn finish_message(&mut self, out: &mut Vec<Event>) {
        let mut content = Vec::with_capacity(self.blocks.len());
        for (_, block) in std::mem::take(&mut self.blocks) {
            match block {
                Open::Text(text) if !text.is_empty() => content.push(ContentBlock::text(text)),
                Open::Text(_) => {}
                Open::Tool { id, name, json, input } => {
                    // A tool block that never got its stop event is still ready now.
                    let input = input.unwrap_or_else(|| {
                        let parsed = parse_arguments(&json);
                        out.push(Event::ToolCallReady {
                            id: ToolUseId::new(id.clone()),
                            name: name.clone(),
                            input: parsed.clone(),
                        });
                        parsed
                    });
                    content.push(ContentBlock::ToolUse {
                        id: ToolUseId::new(id),
                        name,
                        input,
                        provider_data: None,
                    });
                }
                Open::Thinking { thinking, signature } => {
                    let provider_data = (!signature.is_empty()).then(|| json!({ "signature": signature }));
                    content.push(ContentBlock::Thinking {
                        thinking,
                        provider_data,
                    });
                }
                Open::Redacted(data) => content.push(ContentBlock::Thinking {
                    thinking: String::new(),
                    provider_data: Some(json!({ "redacted_data": data })),
                }),
            }
        }
        let stop_reason = match self.stop_reason.as_deref() {
            Some("tool_use") => StopReason::ToolUse,
            Some("max_tokens" | "model_context_window_exceeded") => StopReason::MaxTokens,
            Some("stop_sequence") => StopReason::StopSequence,
            Some("refusal") => StopReason::Refusal,
            // `end_turn`, and `pause_turn` (a server tool paused a long turn) or reasons added later.
            _ => StopReason::EndTurn,
        };
        out.push(Event::MessageFinished {
            message: Message::new(Role::Assistant, content),
            stop_reason,
            usage: self.usage,
        });
    }
}

impl Decoder for EventDecoder {
    fn push(&mut self, payload: &str, out: &mut Vec<Event>) -> seshat_core_types::Result<bool> {
        let event: StreamEvent = serde_json::from_str(payload).map_err(|error| {
            Error::new(ErrorKind::Provider, "the stream sent an event that could not be read").with_source(error)
        })?;
        match event {
            StreamEvent::MessageStart { message } => {
                if let Some(usage) = message.usage {
                    self.update_usage(usage);
                }
            }
            StreamEvent::ContentBlockStart { index, content_block } => self.start(index, content_block, out),
            StreamEvent::ContentBlockDelta { index, delta } => self.delta(index, delta, out),
            StreamEvent::ContentBlockStop { index } => self.stop(index, out),
            StreamEvent::MessageDelta { delta, usage } => {
                if delta.stop_reason.is_some() {
                    self.stop_reason = delta.stop_reason;
                }
                if let Some(usage) = usage {
                    self.update_usage(usage);
                }
            }
            StreamEvent::MessageStop => {
                self.finish_message(out);
                return Ok(true);
            }
            StreamEvent::Error { error } => return Err(stream_error(&error)),
            StreamEvent::Other => {}
        }
        Ok(false)
    }

    fn finish(&mut self, _saw_done: bool, _out: &mut Vec<Event>) -> seshat_core_types::Result<()> {
        // A finished message ends at `message_stop`, which `push` handles: reaching the end first means it was cut.
        Err(Error::new(
            ErrorKind::Unavailable,
            "the stream ended before the answer was finished",
        ))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use seshat_core_types::{ContentBlock, ErrorKind, Event, Message, StopReason, Usage};

    use super::EventDecoder;
    use crate::http::decode_all;

    const TEXT_AND_THINKING: &str = include_str!("../../tests/fixtures/anthropic/text_and_thinking.sse");
    const TOOL_USE: &str = include_str!("../../tests/fixtures/anthropic/tool_use.sse");

    fn decode(stream: &str, piece: usize) -> seshat_core_types::Result<Vec<Event>> {
        decode_all(EventDecoder::default(), stream, piece)
    }

    fn finished(events: &[Event]) -> (&Message, StopReason, Usage) {
        match events.last() {
            Some(Event::MessageFinished {
                message,
                stop_reason,
                usage,
            }) => (message, *stop_reason, *usage),
            other => panic!("expected a finished message last, got {other:?}"),
        }
    }

    #[test]
    fn every_split_of_every_fixture_decodes_the_same() {
        for fixture in [TEXT_AND_THINKING, TOOL_USE] {
            let whole = decode(fixture, fixture.len()).unwrap();
            for piece in [1, 2, 3, 7, 64] {
                assert_eq!(decode(fixture, piece).unwrap(), whole, "split every {piece} bytes");
            }
        }
    }

    #[test]
    fn text_signed_thinking_redacted_thinking_and_cache_usage() {
        let events = decode(TEXT_AND_THINKING, TEXT_AND_THINKING.len()).unwrap();
        assert_eq!(
            events[..3],
            [
                Event::ThinkingDelta {
                    thinking: "The user ".into()
                },
                Event::ThinkingDelta {
                    thinking: "greets.".into()
                },
                Event::TextDelta { text: "Hello, ".into() },
            ]
        );
        let (message, stop_reason, usage) = finished(&events);
        assert_eq!(stop_reason, StopReason::EndTurn);
        assert_eq!(
            message.content,
            [
                ContentBlock::Thinking {
                    thinking: "The user greets.".into(),
                    provider_data: Some(json!({"signature": "EqQBCgIYAh"})),
                },
                ContentBlock::Thinking {
                    thinking: String::new(),
                    provider_data: Some(json!({"redacted_data": "EmwKAhgB"}))
                },
                ContentBlock::text("Hello, caf\u{e9}!"),
            ]
        );
        assert_eq!(
            usage,
            Usage {
                input_tokens: 12,
                output_tokens: 15,
                cache_read_tokens: 2000,
                cache_write_tokens: 300
            }
        );
    }

    #[test]
    fn tool_use_streams_its_arguments() {
        let events = decode(TOOL_USE, 5).unwrap();
        assert!(events.contains(&Event::ToolCallStarted {
            id: "toolu_01".into(),
            name: "read_file".into()
        }));
        let streamed: String = events
            .iter()
            .filter_map(|event| match event {
                Event::ToolCallInputDelta { json, .. } => Some(json.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(streamed, r#"{"path": "README.md"}"#);
        assert!(events.contains(&Event::ToolCallReady {
            id: "toolu_01".into(),
            name: "read_file".into(),
            input: json!({"path": "README.md"}),
        }));
        let (message, stop_reason, usage) = finished(&events);
        assert_eq!(stop_reason, StopReason::ToolUse);
        assert_eq!(message.text(), "Let me read it.");
        assert_eq!(
            message.tool_uses().count(),
            2,
            "a call with no arguments is still a call"
        );
        assert_eq!(
            message.tool_uses().nth(1).map(|call| call.input.clone()),
            Some(json!({}))
        );
        assert_eq!(usage.output_tokens, 40);
    }

    #[test]
    fn an_overloaded_event_mid_stream_is_an_unavailable_provider() {
        let stream = "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":3}}}\n\n\
                      event: error\ndata: {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\",\"message\":\"Overloaded\"}}\n\n";
        let error = decode(stream, 9).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Unavailable);
        assert!(error.is_retryable());
        assert_eq!(error.message(), "Overloaded");
    }

    #[test]
    fn a_stream_cut_before_message_stop_is_a_passing_error() {
        let stream = "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n\
                      data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Hel\"}}\n\n";
        assert_eq!(decode(stream, 4).unwrap_err().kind(), ErrorKind::Unavailable);
    }

    #[test]
    fn stop_reasons() {
        for (wire, reason) in [
            ("end_turn", StopReason::EndTurn),
            ("tool_use", StopReason::ToolUse),
            ("max_tokens", StopReason::MaxTokens),
            ("model_context_window_exceeded", StopReason::MaxTokens),
            ("stop_sequence", StopReason::StopSequence),
            ("refusal", StopReason::Refusal),
            ("pause_turn", StopReason::EndTurn),
        ] {
            let stream = format!(
                "data: {{\"type\":\"message_delta\",\"delta\":{{\"stop_reason\":\"{wire}\"}}}}\n\ndata: {{\"type\":\"message_stop\"}}\n\n"
            );
            let events = decode(&stream, 6).unwrap();
            assert_eq!(finished(&events).1, reason, "{wire}");
        }
    }

    #[test]
    fn unknown_events_and_blocks_are_skipped_and_bad_json_is_an_error() {
        let stream = "data: {\"type\":\"ping\"}\n\ndata: {\"type\":\"something_new\",\"x\":1}\n\n\
                      data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"server_tool_use\",\"id\":\"s\"}}\n\n\
                      data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{}\"}}\n\n\
                      data: {\"type\":\"message_stop\"}\n\n";
        let events = decode(stream, 7).unwrap();
        assert_eq!(events.len(), 1);
        assert!(finished(&events).0.content.is_empty());

        assert_eq!(decode("data: {oops\n\n", 3).unwrap_err().kind(), ErrorKind::Provider);
    }
}
