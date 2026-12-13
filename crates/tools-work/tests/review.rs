//! A review's verdict (14.20c): its shape is checked before the host sees it, and the host's refusal reaches the model.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use seshat_agent_tools::{CancellationToken, ToolContext, ToolOutput, ToolRegistry};
use seshat_tools_work::review::{Decision, Severity, SubmitReview, Verdict};

struct Run {
    registry: ToolRegistry,
    kept: Arc<Mutex<Vec<Verdict>>>,
}

impl Run {
    /// The tool over a host that refuses a plan version other than 2.
    fn new() -> Self {
        let kept: Arc<Mutex<Vec<Verdict>>> = Arc::default();
        let host = Arc::clone(&kept);
        let tool = SubmitReview::new(Arc::new(move |verdict: Verdict| {
            if verdict.plan_version != Some(2) {
                return Err("the plan's version is 2".to_owned());
            }
            host.lock().unwrap().push(verdict);
            Ok("kept".to_owned())
        }));
        let mut registry = ToolRegistry::new();
        registry.register_typed(tool).unwrap();
        Self { registry, kept }
    }

    async fn call(&self, input: Value) -> ToolOutput {
        let ctx = ToolContext::new(".", CancellationToken::new());
        self.registry.call("submit_review", input, &ctx).await
    }

    async fn refused(&self, input: Value, why: &str) {
        let output = self.call(input).await;
        assert!(output.is_error, "should be refused: {}", output.text_content());
        assert!(output.text_content().contains(why), "{}", output.text_content());
    }
}

#[allow(clippy::needless_pass_by_value)] // the tests build each `json!` value in place, read best passed whole
fn verdict(decision: &str, findings: Value) -> Value {
    json!({
        "decision": decision,
        "plan_version": 2,
        "summary": " The diff does what v2 says. ",
        "findings": findings,
        "judged": ["the diff against plan v2", " "],
    })
}

#[tokio::test]
async fn a_valid_verdict_is_kept_trimmed_and_the_tool_is_read_only() {
    let run = Run::new();
    assert!(
        run.registry.is_read_only("submit_review"),
        "a read-only reviewer can submit"
    );
    let output = run
        .call(verdict(
            "changes",
            json!([{"severity": "major", "file": " src/add.js ", "line": 2, "message": "It subtracts."}]),
        ))
        .await;
    assert!(!output.is_error, "{}", output.text_content());
    let kept = run.kept.lock().unwrap();
    let verdict = &kept[0];
    assert_eq!(verdict.decision, Decision::Changes);
    assert_eq!(verdict.summary, "The diff does what v2 says.");
    assert_eq!(verdict.judged, ["the diff against plan v2"]);
    assert_eq!(
        (
            verdict.findings[0].severity,
            verdict.findings[0].file.as_str(),
            verdict.findings[0].line
        ),
        (Severity::Major, "src/add.js", Some(2))
    );
}

#[tokio::test]
async fn a_verdict_of_the_wrong_shape_is_an_error_the_model_reads() {
    let run = Run::new();
    run.refused(
        json!({"decision": "maybe", "summary": "x", "judged": ["y"]}),
        "unknown variant `maybe`",
    )
    .await;
    run.refused(
        json!({"decision": "approve", "summary": "x", "judged": ["y"], "score": 9}),
        "score",
    )
    .await;
    run.refused(
        json!({"decision": "approve", "summary": " ", "judged": ["y"]}),
        "`summary` is empty",
    )
    .await;
    run.refused(
        json!({"decision": "approve", "summary": "x", "judged": []}),
        "`judged` is empty",
    )
    .await;
    run.refused(verdict("changes", json!([])), "says what to change").await;
    run.refused(verdict("block", json!([])), "`block` verdict").await;
    run.refused(
        verdict(
            "approve",
            json!([{"severity": "blocker", "file": "a.rs", "message": "Breaks."}]),
        ),
        "cannot carry a blocker",
    )
    .await;
    run.refused(
        verdict("changes", json!([{"severity": "minor", "file": "", "message": "Hm."}])),
        "finding 1 has no `file`",
    )
    .await;
    run.refused(
        verdict(
            "changes",
            json!([{"severity": "minor", "file": "a.rs", "message": " "}]),
        ),
        "finding 1 has no `message`",
    )
    .await;
    // The shape holds, the host refuses: its reason reaches the model too.
    let mut wrong_version = verdict("approve", json!([]));
    wrong_version["plan_version"] = json!(1);
    run.refused(wrong_version, "the plan's version is 2").await;
    assert!(run.kept.lock().unwrap().is_empty(), "nothing refused is kept");
}
