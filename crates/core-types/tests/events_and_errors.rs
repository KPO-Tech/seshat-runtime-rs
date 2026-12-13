//! JSON shape of stream events, and the behaviour of the shared error type.

use std::error::Error as _;

use serde_json::{Value, json};
use seshat_core_types::{ContentBlock, Error, ErrorKind, Event, Message, Role, StopReason, ToolResultContent, Usage};

// A test helper: clippy.toml exempts `#[test]` functions only.
#[allow(clippy::unwrap_used)]
fn round_trip(event: &Event, expected: &Value) {
    let encoded = serde_json::to_value(event).unwrap();
    assert_eq!(&encoded, expected);
    let decoded: Event = serde_json::from_value(encoded).unwrap();
    assert_eq!(&decoded, event);
}

#[test]
fn delta_events() {
    round_trip(
        &Event::TextDelta { text: "Hel".into() },
        &json!({"type": "text_delta", "text": "Hel"}),
    );
    round_trip(
        &Event::ThinkingDelta { thinking: "hmm".into() },
        &json!({"type": "thinking_delta", "thinking": "hmm"}),
    );
}

#[test]
fn tool_call_events() {
    round_trip(
        &Event::ToolCallStarted {
            id: "call_1".into(),
            name: "read_file".into(),
        },
        &json!({"type": "tool_call_started", "id": "call_1", "name": "read_file"}),
    );
    round_trip(
        &Event::ToolCallInputDelta {
            id: "call_1".into(),
            json: "{\"pa".into(),
        },
        &json!({"type": "tool_call_input_delta", "id": "call_1", "json": "{\"pa"}),
    );
    round_trip(
        &Event::ToolCallReady {
            id: "call_1".into(),
            name: "read_file".into(),
            input: json!({"path": "a"}),
        },
        &json!({"type": "tool_call_ready", "id": "call_1", "name": "read_file", "input": {"path": "a"}}),
    );
}

#[test]
fn tool_result_event_omits_is_error_when_false() {
    let content = vec![ToolResultContent::Text { text: "ok".into() }];
    round_trip(
        &Event::ToolResult {
            tool_use_id: "call_1".into(),
            content: content.clone(),
            is_error: false,
        },
        &json!({"type": "tool_result", "tool_use_id": "call_1", "content": [{"type": "text", "text": "ok"}]}),
    );
    round_trip(
        &Event::ToolResult {
            tool_use_id: "call_2".into(),
            content,
            is_error: true,
        },
        &json!({"type": "tool_result", "tool_use_id": "call_2", "content": [{"type": "text", "text": "ok"}],
                "is_error": true}),
    );
}

#[test]
fn message_finished_carries_the_whole_message() {
    let message = Message::new(
        Role::Assistant,
        vec![
            ContentBlock::Thinking {
                thinking: "plan".into(),
                provider_data: Some(json!({"signature": "sig"})),
            },
            ContentBlock::text("Done."),
        ],
    );
    let usage = Usage {
        input_tokens: 12,
        output_tokens: 3,
        ..Usage::default()
    };
    round_trip(
        &Event::MessageFinished {
            message,
            stop_reason: StopReason::EndTurn,
            usage,
        },
        &json!({
            "type": "message_finished",
            "message": {"role": "assistant", "content": [
                {"type": "thinking", "thinking": "plan", "provider_data": {"signature": "sig"}},
                {"type": "text", "text": "Done."},
            ]},
            "stop_reason": "end_turn",
            "usage": {"input_tokens": 12, "output_tokens": 3},
        }),
    );
}

#[test]
fn unknown_event_type_is_an_error() {
    assert!(serde_json::from_value::<Event>(json!({"type": "error", "message": "x"})).is_err());
}

#[test]
fn error_display_kind_message_and_source() {
    let error = Error::new(ErrorKind::Tool, "no tool named `rm`");
    assert_eq!(error.kind(), ErrorKind::Tool);
    assert_eq!(error.message(), "no tool named `rm`");
    assert_eq!(error.to_string(), "tool error: no tool named `rm`");
    assert!(error.source().is_none());

    let error = Error::new(ErrorKind::Provider, "request failed").with_source(std::io::Error::other("reset"));
    assert_eq!(error.source().map(ToString::to_string).as_deref(), Some("reset"));

    let error = Error::new(ErrorKind::InvalidInput, "bad").with_source("a plain message as the cause");
    assert_eq!(
        error.source().map(ToString::to_string).as_deref(),
        Some("a plain message as the cause")
    );
}

#[test]
fn every_kind_has_a_display() {
    let cases = [
        (ErrorKind::Provider, "provider error"),
        (ErrorKind::Tool, "tool error"),
        (ErrorKind::Cancelled, "cancelled"),
        (ErrorKind::Limit, "limit reached"),
        (ErrorKind::InvalidInput, "invalid input"),
        (ErrorKind::Auth, "authentication failed"),
        (ErrorKind::ContextTooLong, "context too long"),
        (ErrorKind::Unavailable, "provider unavailable"),
        (ErrorKind::Refused, "refused by the provider"),
        (ErrorKind::Storage, "storage error"),
        (ErrorKind::Interrupted, "interrupted for an answer"),
        (ErrorKind::Denied, "denied by a policy"),
    ];
    for (kind, text) in cases {
        assert_eq!(kind.to_string(), text);
    }
    let cancelled = Error::cancelled();
    assert_eq!(cancelled.kind(), ErrorKind::Cancelled);
    assert_eq!(cancelled.to_string(), "cancelled: the run was cancelled");
}

#[test]
fn only_an_unavailable_provider_is_worth_retrying() {
    assert!(Error::new(ErrorKind::Unavailable, "overloaded").is_retryable());
    for kind in [
        ErrorKind::Provider,
        ErrorKind::Auth,
        ErrorKind::ContextTooLong,
        ErrorKind::Refused,
        ErrorKind::Cancelled,
    ] {
        assert!(!Error::new(kind, "x").is_retryable(), "{kind:?}");
    }
}

#[test]
fn error_is_send_sync_and_static() {
    fn assert_bounds<T: Send + Sync + 'static>() {}
    assert_bounds::<Error>();
    assert_bounds::<Event>();
}
