//! Responses API stream events in, [`Event`]s out.

use serde::Deserialize;
use seshat_core_types::{ContentBlock, Error, ErrorKind, Event, Message, Role, StopReason, ToolUseId, Usage};

use crate::http::{Decoder, classify, parse_arguments};

#[derive(Deserialize)]
struct Payload {
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    delta: String,
    item: Option<Item>,
    response: Option<Response>,
    error: Option<WireError>,
}

#[derive(Deserialize)]
struct Item {
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    call_id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    arguments: String,
}

#[derive(Deserialize)]
struct Response {
    usage: Option<WireUsage>,
    error: Option<WireError>,
    incomplete_details: Option<Incomplete>,
}

#[derive(Deserialize)]
struct Incomplete {
    #[serde(default)]
    reason: String,
}

#[derive(Deserialize)]
struct WireUsage {
    #[serde(default)]
    input_tokens: u64,
    #[serde(default)]
    output_tokens: u64,
    input_tokens_details: Option<InputDetails>,
}

#[derive(Deserialize)]
struct InputDetails {
    #[serde(default)]
    cached_tokens: u64,
}

#[derive(Deserialize)]
struct WireError {
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    message: String,
}

struct Call {
    id: String,
    name: String,
    arguments: String,
}

/// Turns the backend's events into the agent's: text as it streams, each function call once complete, then the
/// finished message.
#[derive(Default)]
pub(crate) struct ResponseDecoder {
    text: String,
    calls: Vec<Call>,
}

fn failure(error: &WireError) -> Error {
    let message = if error.message.is_empty() {
        "the response failed".to_owned()
    } else {
        error.message.clone()
    };
    Error::new(classify(None, error.code.as_deref(), &message), message)
}

impl ResponseDecoder {
    fn finish_message(&mut self, response: Option<&Response>, out: &mut Vec<Event>) {
        let usage = response
            .as_ref()
            .and_then(|response| response.usage.as_ref())
            .map_or_else(Usage::default, |usage| {
                let cached = usage
                    .input_tokens_details
                    .as_ref()
                    .map_or(0, |details| details.cached_tokens);
                Usage {
                    input_tokens: usage.input_tokens.saturating_sub(cached),
                    output_tokens: usage.output_tokens,
                    cache_read_tokens: cached,
                    cache_write_tokens: 0,
                }
            });
        let cut = response
            .and_then(|response| response.incomplete_details.as_ref())
            .is_some_and(|details| details.reason == "max_output_tokens");
        let mut content = Vec::with_capacity(self.calls.len() + 1);
        if !self.text.is_empty() {
            content.push(ContentBlock::text(std::mem::take(&mut self.text)));
        }
        let has_calls = !self.calls.is_empty();
        for call in std::mem::take(&mut self.calls) {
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
        let stop_reason = if has_calls {
            StopReason::ToolUse
        } else if cut {
            StopReason::MaxTokens
        } else {
            StopReason::EndTurn
        };
        out.push(Event::MessageFinished {
            message: Message::new(Role::Assistant, content),
            stop_reason,
            usage,
        });
    }
}

impl Decoder for ResponseDecoder {
    fn push(&mut self, payload: &str, out: &mut Vec<Event>) -> seshat_core_types::Result<bool> {
        let payload: Payload = serde_json::from_str(payload).map_err(|error| {
            Error::new(ErrorKind::Provider, "the stream sent a payload that is not valid JSON").with_source(error)
        })?;
        match payload.kind.as_str() {
            "response.output_text.delta" if !payload.delta.is_empty() => {
                self.text.push_str(&payload.delta);
                out.push(Event::TextDelta { text: payload.delta });
            }
            "response.output_item.done" => {
                if let Some(item) = payload.item.filter(|item| item.kind == "function_call") {
                    let id = if item.call_id.is_empty() {
                        format!("call_{}", self.calls.len() + 1)
                    } else {
                        item.call_id
                    };
                    out.push(Event::ToolCallStarted {
                        id: ToolUseId::new(id.clone()),
                        name: item.name.clone(),
                    });
                    if !item.arguments.is_empty() {
                        out.push(Event::ToolCallInputDelta {
                            id: ToolUseId::new(id.clone()),
                            json: item.arguments.clone(),
                        });
                    }
                    self.calls.push(Call {
                        id,
                        name: item.name,
                        arguments: item.arguments,
                    });
                }
            }
            "response.completed" | "response.incomplete" => {
                self.finish_message(payload.response.as_ref(), out);
                return Ok(true);
            }
            "response.failed" => {
                let error = payload.response.and_then(|response| response.error);
                return Err(error.map_or_else(
                    || Error::new(ErrorKind::Provider, "the response failed"),
                    |error| failure(&error),
                ));
            }
            "error" => {
                return Err(payload.error.map_or_else(
                    || Error::new(ErrorKind::Provider, "the stream reported an error"),
                    |error| failure(&error),
                ));
            }
            _ => {}
        }
        Ok(false)
    }

    fn finish(&mut self, _saw_done: bool, _out: &mut Vec<Event>) -> seshat_core_types::Result<()> {
        // Reached only when the stream ended before `response.completed`.
        Err(Error::new(
            ErrorKind::Unavailable,
            "the stream ended before the answer was finished",
        ))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use seshat_core_types::{ErrorKind, Event, StopReason, Usage};

    use super::ResponseDecoder;
    use crate::http::decode_all;

    const STREAM: &str = "event: response.created\ndata: {\"type\":\"response.created\",\"response\":{\"id\":\"r1\"}}\n\n\
        data: {\"type\":\"response.output_text.delta\",\"delta\":\"Let me \"}\n\n\
        data: {\"type\":\"response.output_text.delta\",\"delta\":\"look.\"}\n\n\
        data: {\"type\":\"response.output_item.done\",\"item\":{\"type\":\"function_call\",\"call_id\":\"c1\",\"name\":\"list_dir\",\"arguments\":\"{\\\"path\\\":\\\".\\\"}\"}}\n\n\
        data: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"input_tokens\":120,\"output_tokens\":30,\"input_tokens_details\":{\"cached_tokens\":100}}}}\n\n";

    #[test]
    fn text_and_a_function_call_end_in_a_message() {
        for piece in [1, 7, STREAM.len()] {
            let events = decode_all(ResponseDecoder::default(), STREAM, piece).unwrap();
            assert_eq!(
                events[..2],
                [
                    Event::TextDelta { text: "Let me ".into() },
                    Event::TextDelta { text: "look.".into() }
                ]
            );
            assert!(events.contains(&Event::ToolCallReady {
                id: "c1".into(),
                name: "list_dir".into(),
                input: json!({"path": "."}),
            }));
            let Some(Event::MessageFinished {
                message,
                stop_reason,
                usage,
            }) = events.last()
            else {
                panic!("no finished message: {events:?}")
            };
            assert_eq!(*stop_reason, StopReason::ToolUse);
            assert_eq!(message.text(), "Let me look.");
            assert_eq!(
                *usage,
                Usage {
                    input_tokens: 20,
                    output_tokens: 30,
                    cache_read_tokens: 100,
                    cache_write_tokens: 0
                }
            );
        }
    }

    #[test]
    fn failures_and_cut_streams_are_errors() {
        let failed = "data: {\"type\":\"response.failed\",\"response\":{\"error\":{\"code\":\"rate_limit_exceeded\",\"message\":\"slow down\"}}}\n\n";
        let error = decode_all(ResponseDecoder::default(), failed, 8).unwrap_err();
        assert_eq!((error.kind(), error.message()), (ErrorKind::Unavailable, "slow down"));
        let cut = "data: {\"type\":\"response.output_text.delta\",\"delta\":\"half\"}\n\n";
        let error = decode_all(ResponseDecoder::default(), cut, 8).unwrap_err();
        assert!(error.message().contains("before the answer was finished"));
    }
}
