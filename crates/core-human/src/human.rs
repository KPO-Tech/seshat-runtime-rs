//! The interface, and the three stand-ins that need no interface: a script, a channel and nobody.

use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Mutex, MutexGuard, PoisonError};

use tokio::sync::{mpsc, oneshot};

use crate::ask::{Answer, Ask};

/// The future [`Human::ask`] returns.
pub type HumanFuture<'a> = Pin<Box<dyn Future<Output = Answer> + Send + 'a>>;

/// The person at the other end of a run. A host implements it once (a card in a window, a prompt in a terminal) and the
/// agent uses it for everything it needs from the person: the model's questions and the approvals of calls.
///
/// The run waits for the answer and stops waiting when it is cancelled, so an implementation need not watch for that.
pub trait Human: Send + Sync {
    /// Asks the person. Returns [`Answer::Cancelled`] when they do not answer.
    fn ask<'a>(&'a self, ask: &'a Ask) -> HumanFuture<'a>;
}

/// Nobody is there: every ask is cancelled. For runs no one watches (background work, automation).
#[derive(Clone, Copy, Debug, Default)]
pub struct Unattended;

impl Human for Unattended {
    fn ask<'a>(&'a self, _ask: &'a Ask) -> HumanFuture<'a> {
        Box::pin(std::future::ready(Answer::Cancelled))
    }
}

/// Gives prepared answers in order and records the asks; once out of answers, it cancels. For tests.
#[derive(Debug, Default)]
pub struct ScriptedHuman {
    answers: Mutex<VecDeque<Answer>>,
    asks: Mutex<Vec<Ask>>,
}

impl ScriptedHuman {
    /// A person who answers with `answers`, one per ask.
    #[must_use]
    pub fn new(answers: impl IntoIterator<Item = Answer>) -> Self {
        Self {
            answers: Mutex::new(answers.into_iter().collect()),
            asks: Mutex::default(),
        }
    }

    /// The asks received so far.
    #[must_use]
    pub fn asks(&self) -> Vec<Ask> {
        lock(&self.asks).clone()
    }
}

impl Human for ScriptedHuman {
    fn ask<'a>(&'a self, ask: &'a Ask) -> HumanFuture<'a> {
        lock(&self.asks).push(ask.clone());
        let answer = lock(&self.answers).pop_front().unwrap_or(Answer::Cancelled);
        Box::pin(std::future::ready(answer))
    }
}

/// An ask waiting for the host's answer. Dropping it without an answer cancels it.
#[derive(Debug)]
pub struct PendingAsk {
    ask: Ask,
    reply: oneshot::Sender<Answer>,
}

impl PendingAsk {
    /// What is asked.
    #[must_use]
    pub fn ask(&self) -> &Ask {
        &self.ask
    }

    /// Answers.
    pub fn answer(self, answer: Answer) {
        // The run may have been cancelled meanwhile: nobody waits for the answer then.
        let _ = self.reply.send(answer);
    }

    /// The person does not answer.
    pub fn cancel(self) {
        self.answer(Answer::Cancelled);
    }
}

/// A [`Human`] that hands each ask to the host through a channel. Built with [`human_channel`].
#[derive(Clone, Debug)]
pub struct ChannelHuman {
    sender: mpsc::Sender<PendingAsk>,
}

impl Human for ChannelHuman {
    fn ask<'a>(&'a self, ask: &'a Ask) -> HumanFuture<'a> {
        Box::pin(async move {
            let (reply, answer) = oneshot::channel();
            let pending = PendingAsk {
                ask: ask.clone(),
                reply,
            };
            if self.sender.send(pending).await.is_err() {
                return Answer::Cancelled;
            }
            answer.await.unwrap_or(Answer::Cancelled)
        })
    }
}

/// A [`Human`] and the receiving end the host reads; at most `capacity` asks wait in it.
#[must_use]
pub fn human_channel(capacity: usize) -> (ChannelHuman, mpsc::Receiver<PendingAsk>) {
    let (sender, receiver) = mpsc::channel(capacity.max(1));
    (ChannelHuman { sender }, receiver)
}

// Every update is one push or pop, so a poisoned lock holds consistent data.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
