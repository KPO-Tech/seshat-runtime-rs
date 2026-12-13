//! Human approval: when the policy asks about a call, an [`Approver`] answers.
//!
//! A host usually answers from its interface through a [`ChannelApprover`]; tests use a [`ScriptedApprover`].
//!
//! ```
//! use seshat_agent_loop::approval::{Approval, approval_channel};
//!
//! # tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(async {
//! let (approver, mut pending) = approval_channel(8);
//! // Give `approver` to the agent; the host's interface reads `pending`:
//! tokio::spawn(async move {
//!     while let Some(approval) = pending.recv().await {
//!         println!("{} wants to run {}", approval.request().name, approval.request().input);
//!         approval.approve();
//!     }
//! });
//! # drop(approver);
//! # });
//! ```

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde_json::Value;
use seshat_core_human::{Answer, ApprovalAsk, Ask, Decision, Human};
use seshat_core_types::ToolUseId;
use tokio::sync::{mpsc, oneshot};

/// A call the policy asks about.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ApprovalRequest {
    /// The call.
    pub tool_use_id: ToolUseId,
    /// The tool it names.
    pub name: String,
    /// Its arguments.
    pub input: Value,
    /// Why the policy asks.
    pub reason: String,
    /// Asked every time (a danger): "always" is not offered and would not be kept.
    pub each: bool,
}

/// The answer to an [`ApprovalRequest`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Approval {
    /// Run this call.
    Once,
    /// Run this call, and every later call of this tool the policy would ask about, for the rest of the run. A deny
    /// rule still wins.
    Always,
    /// Do not run it; `reason` is told to the model.
    Deny {
        /// Why.
        reason: String,
    },
}

impl Approval {
    /// A denial with `reason`.
    #[must_use]
    pub fn deny(reason: impl Into<String>) -> Self {
        Self::Deny { reason: reason.into() }
    }
}

/// The future an approver returns.
pub type ApprovalFuture<'a> = Pin<Box<dyn Future<Output = Approval> + Send + 'a>>;

/// Answers the calls the policy asks about. The run waits for the answer, and stops waiting when it is cancelled.
pub trait Approver: Send + Sync {
    /// Answers one request.
    fn approve<'a>(&'a self, request: &'a ApprovalRequest) -> ApprovalFuture<'a>;
}

/// Gives prepared answers in order and records the requests; once out of answers, it denies.
#[derive(Debug, Default)]
pub struct ScriptedApprover {
    answers: Mutex<std::collections::VecDeque<Approval>>,
    requests: Mutex<Vec<ApprovalRequest>>,
}

impl ScriptedApprover {
    /// An approver that answers with `answers`, one per request.
    #[must_use]
    pub fn new(answers: impl IntoIterator<Item = Approval>) -> Self {
        Self {
            answers: Mutex::new(answers.into_iter().collect()),
            requests: Mutex::default(),
        }
    }

    /// The requests received so far.
    #[must_use]
    pub fn requests(&self) -> Vec<ApprovalRequest> {
        lock(&self.requests).clone()
    }
}

impl Approver for ScriptedApprover {
    fn approve<'a>(&'a self, request: &'a ApprovalRequest) -> ApprovalFuture<'a> {
        lock(&self.requests).push(request.clone());
        let answer = lock(&self.answers)
            .pop_front()
            .unwrap_or_else(|| Approval::deny("the scripted approver has no answer left"));
        Box::pin(std::future::ready(answer))
    }
}

/// A request waiting for the host's answer. Dropping it without an answer denies the call.
#[derive(Debug)]
pub struct PendingApproval {
    request: ApprovalRequest,
    reply: oneshot::Sender<Approval>,
}

impl PendingApproval {
    /// What is asked.
    #[must_use]
    pub fn request(&self) -> &ApprovalRequest {
        &self.request
    }

    /// Answers.
    pub fn answer(self, approval: Approval) {
        // The run may have been cancelled meanwhile: nobody waits for the answer then.
        let _ = self.reply.send(approval);
    }

    /// Runs this call.
    pub fn approve(self) {
        self.answer(Approval::Once);
    }

    /// Runs this call and the later ones of this tool, for the run.
    pub fn approve_always(self) {
        self.answer(Approval::Always);
    }

    /// Does not run it.
    pub fn deny(self, reason: impl Into<String>) {
        self.answer(Approval::deny(reason));
    }
}

/// An [`Approver`] that hands each request to the host through a channel. Built with [`approval_channel`].
#[derive(Clone, Debug)]
pub struct ChannelApprover {
    sender: mpsc::Sender<PendingApproval>,
}

impl Approver for ChannelApprover {
    fn approve<'a>(&'a self, request: &'a ApprovalRequest) -> ApprovalFuture<'a> {
        Box::pin(async move {
            let (reply, answer) = oneshot::channel();
            let pending = PendingApproval {
                request: request.clone(),
                reply,
            };
            if self.sender.send(pending).await.is_err() {
                return Approval::deny("nobody is there to approve it");
            }
            answer
                .await
                .unwrap_or_else(|_| Approval::deny("the approval was dropped without an answer"))
        })
    }
}

/// An approver and the receiving end the host reads; at most `capacity` requests wait in it.
#[must_use]
pub fn approval_channel(capacity: usize) -> (ChannelApprover, mpsc::Receiver<PendingApproval>) {
    let (sender, receiver) = mpsc::channel(capacity.max(1));
    (ChannelApprover { sender }, receiver)
}

/// An [`Approver`] that asks a [`Human`]: the calls the policy is unsure about go to the same person as the model's
/// questions. An answer that is not a decision (the person did not answer) denies the call.
#[derive(Clone)]
pub struct HumanApprover {
    human: Arc<dyn Human>,
}

impl HumanApprover {
    /// An approver that asks `human`.
    #[must_use]
    pub fn new(human: Arc<dyn Human>) -> Self {
        Self { human }
    }
}

impl std::fmt::Debug for HumanApprover {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HumanApprover").finish_non_exhaustive()
    }
}

impl Approver for HumanApprover {
    fn approve<'a>(&'a self, request: &'a ApprovalRequest) -> ApprovalFuture<'a> {
        Box::pin(async move {
            let mut approval = ApprovalAsk::new(
                request.tool_use_id.clone(),
                request.name.clone(),
                request.input.clone(),
                request.reason.clone(),
            );
            if request.each {
                approval = approval.asked_each();
            }
            let ask = Ask::Approval(approval);
            match self.human.ask(&ask).await {
                Answer::Decision(Decision::Once) => Approval::Once,
                Answer::Decision(Decision::Always) => Approval::Always,
                Answer::Decision(Decision::Deny { reason }) => Approval::Deny { reason },
                _ => Approval::deny("the person did not answer"),
            }
        })
    }
}

// Every update is one push or pop, so a poisoned lock holds consistent data.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
