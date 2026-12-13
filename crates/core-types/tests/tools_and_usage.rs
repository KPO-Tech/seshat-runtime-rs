//! JSON shapes and arithmetic of tool specs, usage and stop reasons.

use serde_json::json;
use seshat_core_types::{StopReason, ToolSpec, Usage};

#[test]
fn tool_spec_json_shape_and_round_trip() {
    let schema = json!({
        "type": "object",
        "properties": {"path": {"type": "string"}},
        "required": ["path"],
    });
    let spec = ToolSpec::new("read_file", "Read a file.", schema.clone());
    let encoded = serde_json::to_value(&spec).unwrap();
    assert_eq!(
        encoded,
        json!({"name": "read_file", "description": "Read a file.", "input_schema": schema})
    );
    assert_eq!(serde_json::from_value::<ToolSpec>(encoded).unwrap(), spec);
}

#[test]
fn tool_spec_written_by_hand_equals_the_constructor() {
    let decoded: ToolSpec = serde_json::from_str(
        r#"{"name": "list", "description": "List a folder.", "input_schema": {"type": "object", "properties": {}}}"#,
    )
    .unwrap();
    let built = ToolSpec::new("list", "List a folder.", json!({"type": "object", "properties": {}}));
    assert_eq!(decoded, built);
}

#[test]
fn usage_omits_zero_cache_fields_and_defaults_them() {
    let plain = Usage {
        input_tokens: 10,
        output_tokens: 5,
        ..Usage::default()
    };
    assert_eq!(
        serde_json::to_value(plain).unwrap(),
        json!({"input_tokens": 10, "output_tokens": 5})
    );
    assert_eq!(
        serde_json::from_value::<Usage>(json!({"input_tokens": 10, "output_tokens": 5})).unwrap(),
        plain
    );

    let cached = Usage {
        input_tokens: 1,
        output_tokens: 2,
        cache_read_tokens: 3,
        cache_write_tokens: 4,
    };
    let encoded = serde_json::to_value(cached).unwrap();
    assert_eq!(
        encoded,
        json!({"input_tokens": 1, "output_tokens": 2, "cache_read_tokens": 3, "cache_write_tokens": 4})
    );
    assert_eq!(serde_json::from_value::<Usage>(encoded).unwrap(), cached);
}

#[test]
fn usage_totals_and_sums() {
    let a = Usage {
        input_tokens: 1,
        output_tokens: 2,
        cache_read_tokens: 3,
        cache_write_tokens: 4,
    };
    let b = Usage {
        input_tokens: 10,
        output_tokens: 20,
        cache_read_tokens: 30,
        cache_write_tokens: 40,
    };
    assert_eq!(a.total_input_tokens(), 8);
    assert_eq!(a.total_tokens(), 10);
    assert_eq!(
        a + b,
        Usage {
            input_tokens: 11,
            output_tokens: 22,
            cache_read_tokens: 33,
            cache_write_tokens: 44
        }
    );

    let mut run = Usage::default();
    run += a;
    run += b;
    assert_eq!(run, a + b);
}

#[test]
fn usage_sums_saturate() {
    let huge = Usage {
        input_tokens: u64::MAX,
        output_tokens: u64::MAX,
        cache_read_tokens: 1,
        cache_write_tokens: 1,
    };
    assert_eq!(huge.total_input_tokens(), u64::MAX);
    assert_eq!(huge.total_tokens(), u64::MAX);
    let sum = huge + huge;
    assert_eq!(sum.input_tokens, u64::MAX);
    assert_eq!(sum.output_tokens, u64::MAX);
    assert_eq!(sum.cache_read_tokens, 2);
}

#[test]
fn stop_reason_json_values() {
    let cases = [
        (StopReason::EndTurn, "end_turn"),
        (StopReason::ToolUse, "tool_use"),
        (StopReason::MaxTokens, "max_tokens"),
        (StopReason::StopSequence, "stop_sequence"),
        (StopReason::Refusal, "refusal"),
    ];
    for (reason, text) in cases {
        assert_eq!(serde_json::to_value(reason).unwrap(), json!(text));
        assert_eq!(serde_json::from_value::<StopReason>(json!(text)).unwrap(), reason);
    }
    assert!(serde_json::from_value::<StopReason>(json!("max_turns")).is_err());
}
