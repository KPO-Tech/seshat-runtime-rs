//! What a turn in progress shares with the rest of the host: the requests waiting for a person, and the turns running.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use seshat_agent_loop::session::SessionId;
use seshat_core_human::{Answer, Ask, Human, HumanFuture};
use seshat_model_api::CancellationToken;
use tokio::sync::{mpsc, oneshot};

use crate::turn::TurnEvent;
use crate::util::new_id;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // Each update is one insert or remove: a poisoned lock holds consistent data.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The requests (an approval, a question) that wait for an answer, by id.
#[derive(Debug, Default)]
pub(crate) struct Brokers {
    waiting: Mutex<HashMap<String, (String, oneshot::Sender<Answer>)>>,
}

impl Brokers {
    /// Answers the request `id`; `false` when none is waiting under it (answered already, or the turn is over).
    pub(crate) fn answer(&self, id: &str, answer: Answer) -> bool {
        match lock(&self.waiting).remove(id) {
            Some((_, reply)) => {
                // The turn may have been cancelled meanwhile: nobody waits for the answer then.
                let _ = reply.send(answer);
                true
            }
            None => false,
        }
    }

    /// Releases every request of `session` as cancelled.
    pub(crate) fn cancel_session(&self, session: &str) {
        let mut waiting = lock(&self.waiting);
        let ids: Vec<String> = waiting
            .iter()
            .filter(|(_, (owner, _))| owner == session)
            .map(|(id, _)| id.clone())
            .collect();
        for id in ids {
            if let Some((_, reply)) = waiting.remove(&id) {
                let _ = reply.send(Answer::Cancelled);
            }
        }
    }

    fn park(&self, session: &str) -> (String, oneshot::Receiver<Answer>) {
        let id = new_id("ask");
        let (reply, answer) = oneshot::channel();
        lock(&self.waiting).insert(id.clone(), (session.to_owned(), reply));
        (id, answer)
    }
}

/// The `Human` of one turn: it parks the request, says so on the turn's events, and waits for [`Brokers::answer`].
pub(crate) struct BrokerHuman {
    pub(crate) brokers: Arc<Brokers>,
    pub(crate) session: SessionId,
    pub(crate) events: mpsc::UnboundedSender<TurnEvent>,
}

impl Human for BrokerHuman {
    fn ask<'a>(&'a self, ask: &'a Ask) -> HumanFuture<'a> {
        Box::pin(async move {
            let (request_id, answer) = self.brokers.park(self.session.as_str());
            let event = match ask {
                Ask::Approval(approval) => TurnEvent::ApprovalRequested {
                    request_id,
                    tool_use_id: approval.tool_use_id.clone(),
                    tool: approval.tool.clone(),
                    input: approval.input.clone(),
                    reason: approval.reason.clone(),
                    each: approval.each,
                },
                Ask::Questions(questions) => TurnEvent::QuestionAsked {
                    request_id,
                    questions: questions.clone(),
                },
                // A kind of ask this host does not know: nobody can answer it.
                _ => return Answer::Cancelled,
            };
            if self.events.send(event).is_err() {
                return Answer::Cancelled;
            }
            answer.await.unwrap_or(Answer::Cancelled)
        })
    }
}

/// One turn running in a session.
#[derive(Debug)]
struct Entry {
    turn_id: String,
    cancel: CancellationToken,
}

/// The turns running, one per session.
#[derive(Debug, Default)]
pub(crate) struct Running {
    turns: Mutex<HashMap<String, Entry>>,
}

impl Running {
    /// Registers a turn in `session`; `None` when one is already running there.
    pub(crate) fn begin(
        self: &Arc<Self>,
        session: &SessionId,
        turn_id: &str,
        cancel: &CancellationToken,
    ) -> Option<RunGuard> {
        let mut turns = lock(&self.turns);
        if turns.contains_key(session.as_str()) {
            return None;
        }
        turns.insert(
            session.as_str().to_owned(),
            Entry {
                turn_id: turn_id.to_owned(),
                cancel: cancel.clone(),
            },
        );
        Some(RunGuard {
            running: Arc::clone(self),
            session: session.as_str().to_owned(),
        })
    }

    /// Cancels the turn running in `session`; `false` when none is.
    pub(crate) fn interrupt(&self, session: &SessionId) -> bool {
        match lock(&self.turns).get(session.as_str()) {
            Some(entry) => {
                entry.cancel.cancel();
                true
            }
            None => false,
        }
    }

    /// The id of the turn running in `session`.
    pub(crate) fn turn_of(&self, session: &SessionId) -> Option<String> {
        lock(&self.turns).get(session.as_str()).map(|e| e.turn_id.clone())
    }
}

/// Removes its turn from the registry when dropped, however the turn ended.
pub(crate) struct RunGuard {
    running: Arc<Running>,
    session: String,
}

impl Drop for RunGuard {
    fn drop(&mut self) {
        lock(&self.running.turns).remove(&self.session);
    }
}
