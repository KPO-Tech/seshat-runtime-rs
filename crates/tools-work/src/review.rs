//! A review's verdict (feature `plan`, 14.20c): a record with a checked shape, not prose.
//!
//! The reviewer ends its turn with the `submit_review` tool. Its input is decoded with unknown fields refused, then
//! [`Verdict::check`]ed; the host then checks it against the session (the plan version read) and keeps it. Whatever
//! is wrong comes back to the model as an error it reads and can correct.

use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use seshat_agent_tools::{ToolContext, ToolOutput, TypedTool};

/// The most findings a verdict carries, and the longest summary.
pub const MAX_FINDINGS: usize = 100;
const MAX_SUMMARY_CHARS: usize = 4000;

/// What the review decides.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    /// The change does what was approved, and nothing else that matters.
    Approve,
    /// It needs changes first: the findings say which.
    Changes,
    /// It must not go in as it is (a wrong approach, a danger): the findings say why.
    Block,
}

impl Decision {
    /// The word the frontend uses.
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Self::Approve => "approve",
            Self::Changes => "changes",
            Self::Block => "block",
        }
    }
}

/// How much a finding weighs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// Must be fixed before the change goes in.
    Blocker,
    /// Should be fixed.
    Major,
    /// Worth fixing.
    Minor,
    /// A detail.
    Nit,
}

/// One thing the reviewer found.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Finding {
    /// How much it weighs.
    pub severity: Severity,
    /// The file, relative to the project's folder.
    pub file: String,
    /// The line it is about, when it is about one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    /// What is wrong and what to do, in a sentence or two.
    pub message: String,
}

/// The verdict of a review: the input of `submit_review`, and what the host keeps.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Verdict {
    /// approve, changes or block.
    pub decision: Decision,
    /// The version of the plan the change was compared with (the one in your instructions); leave it out when the
    /// conversation has no plan.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_version: Option<u32>,
    /// The verdict in a few sentences, for the person.
    pub summary: String,
    /// What is wrong, one finding each. Required for changes and block.
    #[serde(default)]
    pub findings: Vec<Finding>,
    /// What was looked at to decide: for example "the diff against plan v2", "src/auth.rs", "the checks' results".
    pub judged: Vec<String>,
}

impl Verdict {
    /// The verdict, trimmed, when its shape holds.
    ///
    /// # Errors
    /// What is wrong, in a sentence for the model.
    pub fn check(mut self) -> Result<Self, String> {
        self.summary = trimmed(std::mem::take(&mut self.summary));
        if self.summary.is_empty() {
            return Err("`summary` is empty: say the verdict in a few sentences".to_owned());
        }
        if self.summary.chars().count() > MAX_SUMMARY_CHARS {
            return Err(format!("`summary` is at most {MAX_SUMMARY_CHARS} characters"));
        }
        self.judged = self
            .judged
            .into_iter()
            .map(|item| item.trim().to_owned())
            .filter(|item| !item.is_empty())
            .collect();
        if self.judged.is_empty() {
            return Err("`judged` is empty: say what you looked at to decide".to_owned());
        }
        if self.findings.len() > MAX_FINDINGS {
            return Err(format!("at most {MAX_FINDINGS} findings: keep the ones that matter"));
        }
        for (index, finding) in self.findings.iter_mut().enumerate() {
            finding.file = trimmed(std::mem::take(&mut finding.file));
            finding.message = trimmed(std::mem::take(&mut finding.message));
            if finding.file.is_empty() {
                return Err(format!("finding {} has no `file`", index + 1));
            }
            if finding.message.is_empty() {
                return Err(format!("finding {} has no `message`", index + 1));
            }
        }
        match self.decision {
            Decision::Approve if self.findings.iter().any(|f| f.severity == Severity::Blocker) => {
                Err("an `approve` verdict cannot carry a blocker: decide `changes` or `block`, or lower it".to_owned())
            }
            Decision::Changes | Decision::Block if self.findings.is_empty() => Err(format!(
                "a `{}` verdict says what to change in `findings`",
                self.decision.word()
            )),
            _ => Ok(self),
        }
    }
}

/// `text` without the spaces around it.
fn trimmed(text: String) -> String {
    let kept = text.trim();
    if kept.len() == text.len() {
        text
    } else {
        kept.to_owned()
    }
}

/// What the host does with a checked verdict: keeps it and answers with a line for the model, or refuses it.
pub type OnSubmit = Arc<dyn Fn(Verdict) -> Result<String, String> + Send + Sync>;

/// The `submit_review` tool.
#[derive(Clone)]
pub struct SubmitReview {
    on_submit: OnSubmit,
}

impl SubmitReview {
    /// The tool, handing each checked verdict to `on_submit`.
    #[must_use]
    pub fn new(on_submit: OnSubmit) -> Self {
        Self { on_submit }
    }
}

impl std::fmt::Debug for SubmitReview {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SubmitReview").finish_non_exhaustive()
    }
}

impl TypedTool for SubmitReview {
    type Args = Verdict;

    fn name(&self) -> &'static str {
        "submit_review"
    }

    fn description(&self) -> &'static str {
        "Submit the review's verdict, once you have looked at the change: approve, changes or block, the plan version \
         you compared it with, a summary, a finding for each thing to fix (severity, file, line, message) and what you \
         judged. The host keeps it with the checks' results; the person reads it. Call it once, at the end, then stop."
    }

    fn read_only(&self) -> bool {
        true
    }

    async fn run(&self, verdict: Verdict, _ctx: &ToolContext) -> ToolOutput {
        let verdict = match verdict.check() {
            Ok(verdict) => verdict,
            Err(problem) => return ToolOutput::error(format!("the verdict was not kept: {problem}")),
        };
        match (self.on_submit)(verdict) {
            Ok(line) => ToolOutput::text(line),
            Err(problem) => ToolOutput::error(format!("the verdict was not kept: {problem}")),
        }
    }
}
