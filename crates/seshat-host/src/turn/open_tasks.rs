//! The open-task check (17.4): when the model ends its turn while its own task list still holds unfinished items, it is sent
//! back to work instead (the Go runtime does the same). The list is the model's own promise of what it will do; ending with
//! it half done is the usual way a long job stops short. A few times only: a model that cannot or will not finish them is not
//! asked forever.

use std::fmt::Write as _;
use std::sync::atomic::{AtomicU32, Ordering};

use seshat_agent_loop::hooks::{Hook, HookFuture, TurnEnd};
use seshat_core_types::Message;
use seshat_tools_work::plan::{PlanMode, PlanStatus};
use seshat_tools_work::tasks::{Task, TaskStatus, Tasks};

/// How many times a run is sent back to its open tasks.
pub(crate) const NUDGES: u32 = 2;

/// The hook of the main agent of a turn: its session's task list, and how many times it already sent the run back.
///
/// It also guards the plan: a plan submitted and not yet decided is the person's to decide, so the turn ends there and is not sent
/// back to its tasks, which the model would take for an approval. Only in autonomous mode (`auto`), and outside plan mode, the host decides: it approves
/// the plan itself, through the same call the person's button makes (the page shows it validated), and tells the model so.
pub(crate) struct OpenTasks {
    tasks: Tasks,
    plan: PlanMode,
    auto: bool,
    sent: AtomicU32,
    limit: u32,
}

impl OpenTasks {
    pub(crate) fn new(tasks: Tasks, plan: PlanMode, auto: bool) -> Self {
        Self {
            tasks,
            plan,
            auto,
            sent: AtomicU32::new(0),
            limit: NUDGES,
        }
    }
}

/// What the model is told when the host approved its plan for it.
pub(crate) fn auto_approval() -> String {
    format!(
        "{}This conversation runs in autonomous mode: your plan was approved on the person's behalf. Carry it out now.",
        seshat_agent_loop::HOST_NOTE
    )
}

impl Hook for OpenTasks {
    fn turn_end<'a>(&'a self, _message: &'a Message) -> HookFuture<'a, TurnEnd> {
        Box::pin(async move {
            if self
                .plan
                .current()
                .is_some_and(|plan| plan.status == PlanStatus::Pending)
            {
                // In plan mode (which the person turned on to review the plan) the answer is theirs in every mode.
                if !self.auto || self.plan.is_planning() {
                    // The answer is the person's: the turn ends, and their decision is the next message.
                    return TurnEnd::Done;
                }
                // Approved with plan mode left, as the person's own approval does, so that the plan can be carried out.
                if self.plan.approve(true).is_some() {
                    return TurnEnd::Resume(auto_approval());
                }
            }
            let Some(text) = reminder(&self.tasks.snapshot()) else {
                return TurnEnd::Done;
            };
            // `fetch_add` returns the count before: the run is sent back while it was sent back fewer than `limit` times.
            if self.sent.fetch_add(1, Ordering::SeqCst) >= self.limit {
                return TurnEnd::Done;
            }
            TurnEnd::Resume(text)
        })
    }
}

/// What to tell the model about its unfinished tasks, or `None` when all are done (or it has no list).
pub(crate) fn reminder(tasks: &[Task]) -> Option<String> {
    let open: Vec<&Task> = tasks
        .iter()
        .filter(|task| task.status != TaskStatus::Completed)
        .collect();
    if open.is_empty() {
        return None;
    }
    // A note of the host to the model: the page does not draw it as the person's message.
    let mut text = format!(
        "{}You ended your turn, but your task list still has unfinished items:\n",
        seshat_agent_loop::HOST_NOTE
    );
    for task in open {
        let _ = writeln!(text, "- #{} {} ({})", task.id, task.subject, task.status.word());
    }
    text.push_str(
        "Continue with them. If one is already done, mark it completed; if it is no longer needed, say why and mark it completed.",
    );
    Some(text)
}
