//! The three tools over a [`PlanMode`].

use std::sync::Arc;

use serde_json::{Value, json};
use seshat_core_human::{Answer, Ask, Human, Question, QuestionOption};
use seshat_core_types::ToolSpec;

use super::{PlanMode, Refusal};
use seshat_agent_tools::{Tool, ToolContext, ToolFuture, ToolOutput};

/// The answer that confirms leaving plan mode.
const YES: &str = "Yes, leave plan mode";

#[derive(Clone, Copy)]
enum Which {
    Enter,
    Submit,
    Exit,
}

impl Which {
    fn name(self) -> &'static str {
        match self {
            Self::Enter => "enter_plan_mode",
            Self::Submit => "submit_plan",
            Self::Exit => "exit_plan_mode",
        }
    }
}

struct PlanTool {
    spec: ToolSpec,
    which: Which,
    plan: PlanMode,
}

pub(super) fn all(plan: &PlanMode) -> Vec<Arc<dyn Tool>> {
    let make = |which: Which, description: &str, schema: Value| -> Arc<dyn Tool> {
        Arc::new(PlanTool {
            spec: ToolSpec::new(which.name(), description.trim(), schema),
            which,
            plan: plan.clone(),
        })
    };
    vec![
        make(
            Which::Enter,
            include_str!("../../prompts/plan_enter.md"),
            json!({"type": "object", "properties": {}}),
        ),
        make(
            Which::Submit,
            include_str!("../../prompts/plan_submit.md"),
            json!({
                "type": "object",
                "properties": {
                    "slug": {"type": "string", "description": "A short kebab-case identifier for this plan, for example 'refactor-auth-flow'. The base of the file name."},
                    "content": {"type": "string", "description": "The full plan, in markdown."},
                    "plan_id": {"type": "string", "description": "Optional. The id of the plan to revise, so that this becomes a new version of it."}
                },
                "required": ["slug", "content"]
            }),
        ),
        make(
            Which::Exit,
            include_str!("../../prompts/plan_exit.md"),
            json!({
                "type": "object",
                "properties": {"plan": {"type": "string", "description": "Optional. The plan the user told you to implement, when you did not submit one."}}
            }),
        ),
    ]
}

impl Tool for PlanTool {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    fn call<'a>(&'a self, input: Value, ctx: &'a ToolContext) -> ToolFuture<'a> {
        Box::pin(async move {
            match self.which {
                Which::Enter => self.enter(),
                Which::Submit => self.submit(&input),
                Which::Exit => self.exit(&input, ctx).await,
            }
        })
    }

    /// They change only the plan state, not the user's project: no approval, and they run in plan mode, which is the point.
    fn read_only(&self) -> bool {
        true
    }
}

impl PlanTool {
    fn enter(&self) -> ToolOutput {
        if self.plan.is_planning() {
            return ToolOutput::text("Plan mode is already on.");
        }
        self.plan.enter();
        ToolOutput::text(
            "Entered plan mode.\n\n\
             In plan mode you should:\n\
             1. Explore the project thoroughly with read-only tools.\n\
             2. Clear up anything ambiguous with the user before you design.\n\
             3. Design a concrete, ordered approach.\n\
             4. When it is ready, call submit_plan with the full plan and a short slug.\n\
             5. Wait for the user to review it: they may send feedback or approve.\n\n\
             Do NOT change files or run commands that change things during plan mode: such calls are refused. \
             On approval, follow the approval message: start implementing directly if plan mode was already left for you, \
             or call exit_plan_mode if you are still in plan mode.",
        )
    }

    fn submit(&self, input: &Value) -> ToolOutput {
        let text = |key: &str| input.get(key).and_then(Value::as_str).unwrap_or_default();
        let plan_id = input
            .get("plan_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|id| !id.is_empty());
        let plan = match self.plan.submit(text("slug"), text("content").to_owned(), plan_id) {
            Ok(plan) => plan,
            Err(message) => return ToolOutput::error(message),
        };
        let note = if self.plan.is_planning() {
            "\nPlan mode is on: do NOT call exit_plan_mode before the approval."
        } else {
            ""
        };
        ToolOutput::text(format!(
            "Plan submitted successfully.\n\n\
             Plan ID: {}\nFilename: {}\nVersion: {}\n\n\
             The plan is now pending user review. Stop here and wait: do not start the work yet.\n\
             The user will either:\n\
             - Send feedback (they reply in the conversation: revise and call submit_plan again)\n\
             - Approve it. Then follow the approval message: start the work. If you are in plan mode \
             and the message does not say it was exited for you, call exit_plan_mode first.{note}",
            plan.id, plan.filename, plan.version
        ))
    }

    async fn exit(&self, input: &Value, ctx: &ToolContext) -> ToolOutput {
        let plan = match self.plan.check_exit() {
            Err(Refusal::NotPlanning) => {
                return ToolOutput::error(
                    "not in plan mode: this tool only leaves plan mode, after a plan was written and approved",
                );
            }
            Err(Refusal::UnderReview) => {
                return ToolOutput::error(
                    "the plan is still waiting for the user's review. Do not start implementing: wait for their decision, \
                     and if they asked for changes, revise the plan and call submit_plan again.",
                );
            }
            Ok(plan) => plan,
        };
        let content = if let Some(plan) = plan {
            Some(plan.content)
        } else {
            // No plan was submitted, so no review settled it: the person is asked.
            if let Err(refusal) = confirm_exit(ctx).await {
                return ToolOutput::error(refusal);
            }
            input
                .get("plan")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .filter(|p| !p.trim().is_empty())
        };
        self.plan.exit();
        match content {
            Some(content) => ToolOutput::text(format!(
                "User has approved your plan. You can now start implementing.\n\
                 If you keep a task list, create or refresh it so each step is tracked.\n\n\
                 ## Approved Plan:\n{content}"
            )),
            None => ToolOutput::text("Plan mode is off. You can now start implementing."),
        }
    }
}

/// Asks the person to confirm leaving plan mode when no plan was submitted. `Err` is what the model is told.
async fn confirm_exit(ctx: &ToolContext) -> Result<(), String> {
    let Some(human) = ctx.extension::<Arc<dyn Human>>() else {
        return Err(
            "leaving plan mode without a submitted plan needs the user's approval, and no one can give it here: \
             submit a plan with submit_plan and wait for it to be approved"
                .to_owned(),
        );
    };
    let ask = Ask::Questions(vec![Question::new(
        "Plan mode",
        "Leave plan mode and start making changes?",
        vec![
            QuestionOption::new(YES, "The agent may change files and run commands"),
            QuestionOption::new("No, stay in plan mode", "The agent keeps to reading"),
        ],
    )]);
    let answer = tokio::select! {
        answer = human.ask(&ask) => answer,
        () = ctx.cancel.cancelled() => return Err("the run was cancelled before the user answered".to_owned()),
    };
    match answer {
        Answer::Replies(replies)
            if replies
                .first()
                .is_some_and(|reply| reply.selected.iter().any(|label| label == YES)) =>
        {
            Ok(())
        }
        Answer::Replies(_) => Err("the user wants to stay in plan mode".to_owned()),
        _ => Err("the user did not answer: plan mode stays on".to_owned()),
    }
}
