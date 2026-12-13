//! The JSON shape of messages is a contract: these tests pin it exactly and check every variant round-trips.

use serde_json::{Value, json};
use seshat_core_types::{ContentBlock, ImageSource, Message, Role, ToolResultContent, ToolUseId};

// A test helper: clippy.toml exempts `#[test]` functions only.
#[allow(clippy::unwrap_used)]
fn round_trip(message: &Message, expected: &Value) {
    let encoded = serde_json::to_value(message).unwrap();
    assert_eq!(&encoded, expected);
    let decoded: Message = serde_json::from_value(encoded).unwrap();
    assert_eq!(&decoded, message);
}

#[test]
fn text_messages() {
    round_trip(
        &Message::user("Hello"),
        &json!({"role": "user", "content": [{"type": "text", "text": "Hello"}]}),
    );
    round_trip(
        &Message::assistant("Hi"),
        &json!({"role": "assistant", "content": [{"type": "text", "text": "Hi"}]}),
    );
}

#[test]
fn images() {
    let message = Message::new(
        Role::User,
        vec![
            ContentBlock::Image {
                source: ImageSource::Base64 {
                    media_type: "image/png".into(),
                    data: "iVBORw0".into(),
                },
            },
            ContentBlock::Image {
                source: ImageSource::Url {
                    url: "https://example.com/a.png".into(),
                },
            },
        ],
    );
    round_trip(
        &message,
        &json!({"role": "user", "content": [
            {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "iVBORw0"}},
            {"type": "image", "source": {"type": "url", "url": "https://example.com/a.png"}},
        ]}),
    );
}

#[test]
fn tool_use_without_and_with_provider_data() {
    let message = Message::new(
        Role::Assistant,
        vec![
            ContentBlock::ToolUse {
                id: ToolUseId::new("call_1"),
                name: "read_file".into(),
                input: json!({"path": "README.md"}),
                provider_data: None,
            },
            ContentBlock::ToolUse {
                id: ToolUseId::new("call_2"),
                name: "list".into(),
                input: json!({}),
                provider_data: Some(json!({"thought_signature": "abc"})),
            },
        ],
    );
    round_trip(
        &message,
        &json!({"role": "assistant", "content": [
            {"type": "tool_use", "id": "call_1", "name": "read_file", "input": {"path": "README.md"}},
            {"type": "tool_use", "id": "call_2", "name": "list", "input": {},
             "provider_data": {"thought_signature": "abc"}},
        ]}),
    );
}

#[test]
fn tool_results_omit_is_error_when_false() {
    let message = Message::new(
        Role::User,
        vec![
            ContentBlock::tool_result("call_1", "# Seshat"),
            ContentBlock::tool_error("call_2", "not found"),
            ContentBlock::ToolResult {
                tool_use_id: "call_3".into(),
                content: vec![
                    ToolResultContent::Text {
                        text: "screenshot:".into(),
                    },
                    ToolResultContent::Image {
                        source: ImageSource::Base64 {
                            media_type: "image/jpeg".into(),
                            data: "/9j/".into(),
                        },
                    },
                ],
                is_error: false,
            },
        ],
    );
    round_trip(
        &message,
        &json!({"role": "user", "content": [
            {"type": "tool_result", "tool_use_id": "call_1", "content": [{"type": "text", "text": "# Seshat"}]},
            {"type": "tool_result", "tool_use_id": "call_2", "content": [{"type": "text", "text": "not found"}],
             "is_error": true},
            {"type": "tool_result", "tool_use_id": "call_3", "content": [
                {"type": "text", "text": "screenshot:"},
                {"type": "image", "source": {"type": "base64", "media_type": "image/jpeg", "data": "/9j/"}},
            ]},
        ]}),
    );
}

#[test]
fn thinking() {
    let message = Message::new(
        Role::Assistant,
        vec![
            ContentBlock::Thinking {
                thinking: "plain".into(),
                provider_data: None,
            },
            ContentBlock::Thinking {
                thinking: "signed".into(),
                provider_data: Some(json!({"signature": "sig"})),
            },
        ],
    );
    round_trip(
        &message,
        &json!({"role": "assistant", "content": [
            {"type": "thinking", "thinking": "plain"},
            {"type": "thinking", "thinking": "signed", "provider_data": {"signature": "sig"}},
        ]}),
    );
}

#[test]
fn missing_optional_fields_decode_to_defaults() {
    let block: ContentBlock =
        serde_json::from_value(json!({"type": "tool_result", "tool_use_id": "c", "content": []})).unwrap();
    assert_eq!(
        block,
        ContentBlock::ToolResult {
            tool_use_id: "c".into(),
            content: vec![],
            is_error: false
        }
    );
}

#[test]
fn unknown_block_type_is_an_error() {
    let result = serde_json::from_value::<ContentBlock>(json!({"type": "audio", "data": "x"}));
    assert!(result.is_err());
}

#[test]
fn readers() {
    let message = Message::new(
        Role::Assistant,
        vec![
            ContentBlock::Thinking {
                thinking: "hidden".into(),
                provider_data: None,
            },
            ContentBlock::text("Let me "),
            ContentBlock::ToolUse {
                id: "call_1".into(),
                name: "read_file".into(),
                input: json!({"path": "a"}),
                provider_data: None,
            },
            ContentBlock::text("look."),
        ],
    );
    assert_eq!(message.text(), "Let me look.");

    let uses: Vec<_> = message.tool_uses().collect();
    assert_eq!(uses.len(), 1);
    assert_eq!(uses[0].id.as_str(), "call_1");
    assert_eq!(uses[0].name, "read_file");
    assert_eq!(uses[0].input, &json!({"path": "a"}));
    assert_eq!(message.tool_results().count(), 0);

    let results = Message::new(
        Role::User,
        vec![
            ContentBlock::tool_result("call_1", "ok"),
            ContentBlock::tool_error("call_2", "boom"),
        ],
    );
    let read: Vec<_> = results
        .tool_results()
        .map(|r| (r.tool_use_id.to_string(), r.is_error))
        .collect();
    assert_eq!(read, [("call_1".to_owned(), false), ("call_2".to_owned(), true)]);
    assert_eq!(results.text(), "");
}
