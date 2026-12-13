//! A review's verdict, kept by the host (14.20c).
//!
//! The built-in `reviewer` preset reads the change against the approved plan, read only, and ends with
//! `submit_review`. The host checks the verdict against the session (the plan version it names), attaches what it ran
//! itself (the session's last checks, 14.20b) and keeps every verdict beside the plan, so a loop's rounds stay.

use std::fmt::Write as _;
use std::sync::Arc;

use seshat_agent_loop::session::SessionId;
use seshat_tools_work::plan::{Plan, PlanStatus};
use seshat_tools_work::review::{SubmitReview, Verdict};

use crate::host::Host;
use crate::project::checks::ChecksRun;
use crate::turn::agents::AgentPreset;
use crate::turn::state::SessionState;
use crate::util::now;

/// The slug of the built-in reviewer.
pub const REVIEWER: &str = "reviewer";

/// The tool a preset submits its verdict with.
pub(crate) const SUBMIT_REVIEW: &str = "submit_review";

/// The built-in reviewer: read only, it compares the change with the approved plan and submits a verdict.
#[must_use]
pub(crate) fn reviewer() -> AgentPreset {
    let mut preset = AgentPreset::new(REVIEWER, "Reviewer");
    "Review a change against its approved plan and give a verdict.".clone_into(&mut preset.when_to_use);
    include_str!("../../prompts/reviewer.md")
        .trim()
        .clone_into(&mut preset.system_prompt);
    preset.permission_mode = Some("read_only".to_owned());
    preset.icon = Some("review".to_owned());
    preset
}

/// Whether a preset's turns submit a verdict: the reviewer, or a preset that names the tool.
pub(crate) fn reviews(preset: &AgentPreset) -> bool {
    preset.slug == REVIEWER
        || preset
            .tools
            .as_ref()
            .is_some_and(|tools| tools.iter().any(|t| t == SUBMIT_REVIEW))
}

/// A verdict as the host keeps it.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub struct ReviewRecord {
    /// When it was submitted, in seconds since the Unix epoch.
    pub at: u64,
    /// The verdict, as checked.
    pub verdict: Verdict,
    /// The id of the plan it was compared with, when the session has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_id: Option<String>,
    /// The session's last checks when it was submitted, attached by the host: what was proven, beside what was judged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checks: Option<ChecksRun>,
}

impl Host {
    /// The verdicts of the session, the first first.
    ///
    /// # Errors
    /// The id is not a plain id.
    pub fn reviews(&self, session: &SessionId) -> seshat_core_types::Result<Vec<ReviewRecord>> {
        Ok(self.state(session)?.reviews())
    }
}

/// The `submit_review` tool of a turn: the plan version is checked against the session's plan, then the verdict is
/// kept with the session's last checks.
pub(crate) fn review_tool(state: &Arc<SessionState>) -> SubmitReview {
    let state = Arc::clone(state);
    SubmitReview::new(Arc::new(move |verdict: Verdict| {
        let plan = state.review_plan();
        let versions = if plan.is_some() {
            state.plan.versions()
        } else {
            Vec::new()
        };
        match (&plan, verdict.plan_version) {
            (Some(plan), None) => {
                return Err(format!(
                    "say which version of the plan you compared the change with (`plan_version`; the current one is {})",
                    plan.version
                ));
            }
            (Some(plan), Some(version))
                if !versions.iter().any(|v| v.version == version) && version != plan.version =>
            {
                return Err(format!(
                    "the plan has no version {version} (the current one is {})",
                    plan.version
                ));
            }
            (None, Some(_)) => return Err("this change has no plan: leave `plan_version` out".to_owned()),
            _ => {}
        }
        let decision = verdict.decision.word();
        let record = ReviewRecord {
            at: now(),
            plan_id: plan.map(|p| p.id),
            checks: state.last_checks(),
            verdict,
        };
        state
            .record_review(record)
            .map_err(|e| format!("the verdict could not be saved: {}", e.message()))?;
        Ok(format!(
            "The verdict ({decision}) is kept with the checks' results; the person reads it. Your review is done: stop here."
        ))
    }))
}

/// What a reviewer's turn is given besides its instructions: the plan to compare with and the last checks.
pub(crate) fn review_context(state: &SessionState) -> String {
    let mut text = String::from("# The review's material\n\n");
    match approved_plan(state) {
        Some((plan, approved)) => {
            let _ = writeln!(
                text,
                "## The plan, version {}{}\n\n{}\n",
                plan.version,
                if approved { " (approved)" } else { " (not approved yet)" },
                plan.content.trim()
            );
        }
        None => {
            text.push_str("## The plan\n\nThis change has no plan: judge it against the request.\n\n");
        }
    }
    match state.last_checks() {
        Some(run) => {
            text.push_str("## The project's checks, as the host ran them\n\n");
            for result in &run.results {
                text.push_str("- ");
                text.push_str(&result.line());
                text.push('\n');
            }
        }
        None => text.push_str(
            "## The project's checks\n\nThey have not run in this conversation: say so in `judged` rather than assume.\n",
        ),
    }
    text
}

/// The last approved version of the session's plan, else the current one (not approved).
fn approved_plan(state: &SessionState) -> Option<(Plan, bool)> {
    let current = state.review_plan()?;
    if current.status == PlanStatus::Approved {
        return Some((current, true));
    }
    match state
        .plan
        .versions()
        .into_iter()
        .rev()
        .find(|v| v.status == PlanStatus::Approved)
    {
        Some(plan) => Some((plan, true)),
        None => Some((current, false)),
    }
}
