//! Tools and the registry: generated schemas, and every way a call can go wrong ending as an output the model reads.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::time::Duration;

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use seshat_agent_tools::{
    CancellationToken, Tool, ToolContext, ToolFuture, ToolOutput, ToolRegistry, Typed, TypedTool,
};
use seshat_core_types::{ContentBlock, ErrorKind, ImageSource, ToolResultContent, ToolSpec};

/// Arguments of `read_file`.
#[derive(Deserialize, JsonSchema)]
struct ReadFileArgs {
    /// Path of the file, relative to the working directory.
    path: String,
    /// First line to read, from 1.
    offset: Option<u32>,
}

struct ReadFile;

impl TypedTool for ReadFile {
    type Args = ReadFileArgs;

    fn name(&self) -> &'static str {
        "read_file"
    }

    fn description(&self) -> &'static str {
        "Read a text file of the workspace."
    }

    async fn run(&self, args: ReadFileArgs, _ctx: &ToolContext) -> ToolOutput {
        ToolOutput::text(format!("{} from line {}", args.path, args.offset.unwrap_or(1)))
    }
}

/// No arguments.
#[derive(Deserialize, JsonSchema)]
struct NoArgs {}

/// A tool that panics, as buggy code would.
struct Panics;

impl TypedTool for Panics {
    type Args = NoArgs;

    fn name(&self) -> &'static str {
        "panics"
    }

    fn description(&self) -> &'static str {
        "Always panics."
    }

    async fn run(&self, _args: NoArgs, _ctx: &ToolContext) -> ToolOutput {
        panic!("bug in the tool")
    }
}

/// A tool that would run for an hour and ignores its cancel token.
struct Slow;

impl TypedTool for Slow {
    type Args = NoArgs;

    fn name(&self) -> &'static str {
        "slow"
    }

    fn description(&self) -> &'static str {
        "Takes an hour."
    }

    async fn run(&self, _args: NoArgs, _ctx: &ToolContext) -> ToolOutput {
        tokio::time::sleep(Duration::from_hours(1)).await;
        ToolOutput::text("done")
    }
}

/// A tool written against the raw trait, with a hand-written schema.
struct Echo {
    spec: ToolSpec,
}

impl Echo {
    fn new(schema: Value) -> Self {
        Self {
            spec: ToolSpec::new("echo", "Echoes its arguments.", schema),
        }
    }
}

impl Tool for Echo {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    fn call<'a>(&'a self, input: Value, _ctx: &'a ToolContext) -> ToolFuture<'a> {
        Box::pin(async move { ToolOutput::json(&input) })
    }
}

fn ctx() -> ToolContext {
    ToolContext::new(".", CancellationToken::new())
}

fn registry() -> ToolRegistry {
    let mut registry = ToolRegistry::new();
    registry.register_typed(ReadFile).unwrap();
    registry.register_typed(Panics).unwrap();
    registry
        .register(Arc::new(Echo::new(json!({"type": "object", "properties": {}}))))
        .unwrap();
    registry
}

#[test]
fn a_generated_schema_equals_the_one_written_by_hand() {
    let generated = Typed::new(ReadFile).spec().clone();
    let by_hand = ToolSpec::new(
        "read_file",
        "Read a text file of the workspace.",
        json!({
            "description": "Arguments of `read_file`.",
            "type": "object",
            "properties": {
                "path": {"type": "string", "description": "Path of the file, relative to the working directory."},
                "offset": {
                    "type": ["integer", "null"],
                    "format": "uint32",
                    "minimum": 0,
                    "description": "First line to read, from 1."
                },
            },
            "required": ["path"],
        }),
    );
    assert_eq!(generated, by_hand);
}

#[test]
fn an_argument_less_tool_has_an_object_schema_with_properties() {
    assert_eq!(
        Typed::new(Slow).spec().input_schema,
        json!({"description": "No arguments.", "type": "object", "properties": {}})
    );
}

#[tokio::test]
async fn a_typed_call_decodes_its_arguments() {
    let output = registry()
        .call("read_file", json!({"path": "a.txt", "offset": 3}), &ctx())
        .await;
    assert!(!output.is_error);
    assert_eq!(output.text_content(), "a.txt from line 3");
    let output = registry().call("read_file", json!({"path": "a.txt"}), &ctx()).await;
    assert_eq!(output.text_content(), "a.txt from line 1");
}

#[tokio::test]
async fn invalid_arguments_are_an_error_the_model_can_read() {
    let registry = registry();
    for (input, message) in [
        (json!({}), "invalid arguments for `read_file`: missing field `path`"),
        (
            json!({"path": 7}),
            "invalid arguments for `read_file`: invalid type: integer `7`, expected a string",
        ),
        (
            json!({"path": "a", "offset": -1}),
            "invalid arguments for `read_file`: invalid value: integer `-1`, expected u32",
        ),
        (
            json!([1, 2]),
            "the arguments for `read_file` must be a JSON object, not an array",
        ),
    ] {
        let output = registry.call("read_file", input, &ctx()).await;
        assert!(output.is_error);
        assert_eq!(output.text_content(), message);
    }
}

#[tokio::test]
async fn null_arguments_count_as_an_empty_object() {
    let output = registry().call("panics", Value::Null, &ctx()).await;
    // Decoded fine, so the tool ran (and panicked): `null` was not refused.
    assert_eq!(output.text_content(), "the tool `panics` failed unexpectedly");
    let output = registry().call("read_file", Value::Null, &ctx()).await;
    assert_eq!(
        output.text_content(),
        "invalid arguments for `read_file`: missing field `path`"
    );
    let output = registry().call("read_file", json!(3), &ctx()).await;
    assert_eq!(
        output.text_content(),
        "the arguments for `read_file` must be a JSON object, not a number"
    );
}

#[tokio::test]
async fn unparseable_argument_json_is_reported_with_a_short_preview() {
    let output = registry()
        .call("read_file", Value::String("{\"path\": ".into()), &ctx())
        .await;
    assert!(output.is_error);
    assert_eq!(
        output.text_content(),
        "the arguments for `read_file` are not valid JSON: {\"path\": . Send them again as a JSON object, every text \
         value in double quotes, for example {\"path\":\"...\"}",
        "the shape of valid arguments, from the tool's schema"
    );

    let long = "x".repeat(500);
    let output = registry().call("read_file", Value::String(long), &ctx()).await;
    assert!(output.text_content().contains(&format!("{}.... Send", "x".repeat(200))));
}

#[tokio::test]
async fn an_unknown_tool_lists_the_known_ones() {
    let output = registry().call("write_file", json!({}), &ctx()).await;
    assert!(output.is_error);
    assert_eq!(
        output.text_content(),
        "there is no tool named `write_file`; the tools are `read_file`, `panics`, `echo`"
    );
}

#[tokio::test]
async fn a_panicking_tool_is_an_error_output_and_the_registry_still_works() {
    let registry = registry();
    let output = registry.call("panics", json!({}), &ctx()).await;
    assert!(output.is_error);
    assert_eq!(output.text_content(), "the tool `panics` failed unexpectedly");
    assert!(!registry.call("read_file", json!({"path": "a"}), &ctx()).await.is_error);
}

#[tokio::test(start_paused = true)]
async fn cancellation_ends_a_call_that_ignores_its_token() {
    let mut registry = ToolRegistry::new();
    registry.register_typed(Slow).unwrap();
    let ctx = ctx();
    let cancel = ctx.cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(1)).await;
        cancel.cancel();
    });
    let started = tokio::time::Instant::now();
    let output = registry.call("slow", json!({}), &ctx).await;
    assert!(output.is_error);
    assert_eq!(output.text_content(), "the call to `slow` was cancelled");
    assert_eq!(started.elapsed(), Duration::from_secs(1));

    // Already cancelled: the tool does not start.
    assert_eq!(
        registry.call("slow", json!({}), &ctx).await.text_content(),
        "the call to `slow` was cancelled"
    );
}

#[test]
fn registration_refuses_duplicates_bad_names_and_non_object_schemas() {
    let mut registry = registry();
    let duplicate = registry.register_typed(ReadFile).unwrap_err();
    assert_eq!(duplicate.kind(), ErrorKind::InvalidInput);
    assert_eq!(duplicate.message(), "a tool named `read_file` is already registered");

    let not_object = ToolRegistry::new()
        .register(Arc::new(Echo::new(json!({"type": "string"}))))
        .unwrap_err();
    assert_eq!(
        not_object.message(),
        "the input schema of `echo` must be an object schema"
    );

    for name in ["", "has space", "dot.ted", "\u{e9}t\u{e9}", &"x".repeat(65)] {
        let mut tool = Echo::new(json!({"type": "object"}));
        tool.spec.name = name.to_owned();
        let error = ToolRegistry::new().register(Arc::new(tool)).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidInput, "{name:?}");
    }
    let mut tool = Echo::new(json!({"type": "object"}));
    tool.spec.name = "ok_name-64".to_owned();
    ToolRegistry::new().register(Arc::new(tool)).unwrap();
}

#[test]
fn specs_and_names_keep_registration_order() {
    let registry = registry();
    assert_eq!(registry.len(), 3);
    assert_eq!(registry.names().collect::<Vec<_>>(), ["read_file", "panics", "echo"]);
    assert_eq!(registry.specs()[2].name, "echo");
    assert!(registry.get("panics").is_some() && registry.get("nope").is_none());
    assert_eq!(
        format!("{registry:?}"),
        r#"ToolRegistry { tools: ["read_file", "panics", "echo"] }"#
    );
}

#[tokio::test]
async fn outputs_become_tool_result_blocks() {
    let output = registry().call("echo", json!({"a": 1}), &ctx()).await;
    assert_eq!(output.structured, Some(json!({"a": 1})));
    let image = ImageSource::Url {
        url: "https://example.com/s.png".into(),
    };
    let block = output.with_image(image.clone()).into_block("call_1".into());
    assert_eq!(
        block,
        ContentBlock::ToolResult {
            tool_use_id: "call_1".into(),
            content: vec![
                ToolResultContent::Text {
                    text: r#"{"a":1}"#.into()
                },
                ToolResultContent::Image { source: image },
            ],
            is_error: false,
        }
    );
    let failed = ToolOutput::error("boom").into_block("call_2".into());
    assert!(matches!(failed, ContentBlock::ToolResult { is_error: true, .. }));
}

#[tokio::test]
async fn arguments_with_a_plain_mistake_are_read_and_the_model_is_told() {
    let output = registry()
        .call(
            "read_file",
            Value::String("{\"path\":notes.txt, \"offset\": 3,}".into()),
            &ctx(),
        )
        .await;
    assert!(!output.is_error, "{}", output.text_content());
    let text = output.text_content();
    assert!(text.starts_with("notes.txt from line 3"), "the tool ran: {text}");
    // The keys' order is serde_json's: sorted, or as written when a crate of the build turns `preserve_order` on (the
    // window's does).
    let read = text
        .split("read as ")
        .nth(1)
        .and_then(|rest| rest.split(". ").next())
        .unwrap_or("");
    assert!(
        text.contains("were not valid JSON")
            && serde_json::from_str::<Value>(read).ok() == Some(serde_json::json!({"path": "notes.txt", "offset": 3})),
        "the model is told how they were read: {text}"
    );

    let unclear = registry()
        .call("read_file", Value::String("{'path': 'notes.txt'}".into()), &ctx())
        .await;
    assert!(
        unclear.is_error && unclear.text_content().contains("not valid JSON"),
        "single quotes are not guessed at"
    );
}
