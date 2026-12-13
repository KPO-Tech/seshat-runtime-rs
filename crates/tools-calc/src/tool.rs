//! `calculate`: exact arithmetic, finance and statistics for the model.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use schemars::JsonSchema;
use serde::Deserialize;

use super::{Context, ErrorCode, Value, evaluate, parse};
use seshat_agent_tools::{ToolContext, ToolOutput, TypedTool};

/// The most expressions in one call.
const MAX_EXPRESSIONS: usize = 100;
/// The longest expression.
const MAX_LENGTH: usize = 4_000;

/// Arguments of `calculate`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CalculateArgs {
    /// The expressions, in spreadsheet syntax, each with or without its leading `=`.
    pub expressions: Vec<String>,
    /// Names the expressions may use, with their numbers: `{"capital": 5000000, "rate": 0.08}`.
    #[serde(default)]
    pub variables: BTreeMap<String, f64>,
}

/// Computes expressions exactly.
#[derive(Clone, Copy, Debug, Default)]
pub struct Calculate;

/// The names of a call; there are no cells.
struct Variables(BTreeMap<String, f64>);

impl Context for Variables {
    fn cell(&self, _sheet: &str, _row: u32, _column: u16) -> Value {
        Value::Error(ErrorCode::Ref)
    }

    fn name(&self, name: &str) -> Option<Value> {
        self.0.get(&name.to_lowercase()).map(|number| Value::Number(*number))
    }
}

impl TypedTool for Calculate {
    type Args = CalculateArgs;

    fn name(&self) -> &'static str {
        "calculate"
    }

    fn description(&self) -> &'static str {
        "Compute exactly instead of by hand: arithmetic (+ - * / ^ %), ROUND, IF, SUM, AVERAGE, MEDIAN, STDEV, VAR, \
         PERCENTILE, MIN, MAX, and finance: PMT (loan payment), FV, PV, NPER, RATE, NPV, IRR (internal rate of return), \
         RRI (growth rate). Spreadsheet syntax, many expressions per call, e.g. `=PMT(8%/12, 120, -5000000)` or \
         `=IRR(-1000, 300, 400, 500)`. Money paid out is negative, as in a spreadsheet. Use `variables` for named inputs."
    }

    fn read_only(&self) -> bool {
        true
    }

    async fn run(&self, args: CalculateArgs, _ctx: &ToolContext) -> ToolOutput {
        if args.expressions.is_empty() {
            return ToolOutput::error("`expressions` is empty: give at least one");
        }
        if args.expressions.len() > MAX_EXPRESSIONS {
            return ToolOutput::error(format!(
                "{} expressions: at most {MAX_EXPRESSIONS} in one call",
                args.expressions.len()
            ));
        }
        let variables = Variables(
            args.variables
                .into_iter()
                .map(|(name, number)| (name.to_lowercase(), number))
                .collect(),
        );
        let mut out = String::new();
        let mut failed = 0;
        for expression in &args.expressions {
            let shown = expression.trim();
            if shown.len() > MAX_LENGTH {
                let _ = writeln!(
                    out,
                    "{}... = error: longer than {MAX_LENGTH} characters",
                    &shown[..40.min(shown.len())]
                );
                failed += 1;
                continue;
            }
            match parse(shown) {
                Err(why) => {
                    failed += 1;
                    let _ = writeln!(out, "{shown} = error: {why}");
                }
                Ok(expr) => match evaluate(&expr, &variables, "") {
                    Value::Error(code) => {
                        failed += 1;
                        let _ = writeln!(out, "{shown} = {code}{}", hint(code));
                    }
                    value => {
                        let _ = writeln!(out, "{shown} = {}", value.shown());
                    }
                },
            }
        }
        let mut output = ToolOutput::text(out.trim_end().to_owned());
        output.is_error = failed == args.expressions.len();
        output
    }
}

/// What an error of the engine most often means, for the model.
fn hint(code: ErrorCode) -> &'static str {
    match code {
        ErrorCode::Name => " (an unknown name or function: give the names in `variables`)",
        ErrorCode::Ref => " (there are no cells here: write the numbers or use `variables`)",
        ErrorCode::Div0 => " (division by zero)",
        ErrorCode::Num => " (no such number: a root of a negative, or no solution found)",
        ErrorCode::Value => " (a value of the wrong kind, or the wrong number of arguments)",
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use seshat_agent_tools::{CancellationToken, ToolContext, ToolRegistry};

    async fn call(input: serde_json::Value) -> seshat_agent_tools::ToolOutput {
        let mut registry = ToolRegistry::new();
        crate::register(&mut registry).unwrap();
        let dir = tempfile::tempdir().unwrap();
        registry
            .call(
                "calculate",
                input,
                &ToolContext::new(dir.path(), CancellationToken::new()),
            )
            .await
    }

    #[tokio::test]
    async fn expressions_are_computed_with_their_names() {
        let output = call(json!({
            "expressions": ["=PMT(rate/12, 120, -capital)", "1+1", "=ROUND(NPV(10%, 100, 100, 100), 2)", "=1/0", "=SUM(", "=nope"],
            "variables": {"Capital": 5_000_000, "RATE": 0.08}
        }))
        .await;
        let text = output.text_content();
        assert!(!output.is_error, "{text}");
        assert!(text.contains("=PMT(rate/12, 120, -capital) = 60663.797"), "{text}");
        assert!(text.contains("1+1 = 2"), "{text}");
        assert!(text.contains("= 248.69"), "{text}");
        assert!(text.contains("=1/0 = #DIV/0!"), "{text}");
        assert!(text.contains("=SUM( = error:"), "{text}");
        assert!(text.contains("=nope = #NAME?"), "{text}");
    }

    #[tokio::test]
    async fn nothing_to_compute_is_an_error() {
        assert!(call(json!({"expressions": []})).await.is_error);
        assert!(call(json!({"expressions": ["=1/0"]})).await.is_error);
    }
}
