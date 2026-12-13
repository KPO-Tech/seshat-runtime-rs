//! Sub-agents kept with their conversation (14.15): what a turn sees of each child is gathered here, and when a child
//! ends its whole conversation is kept as a session of its own, linked to the conversation and to the call that started
//! it, so that its work is found again after a restart.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use seshat_agent_loop::session::SessionId;
use seshat_agent_team::ChildEvent;
use seshat_core_types::{Message, ToolUseId};

use crate::store::sessions::{ChildOutcome, KeptChild, Sessions};
use crate::util::now;

/// What was seen of one child until it ends.
#[derive(Default)]
struct Seen {
    agent_type: String,
    task: String,
    started_at: u64,
    transcript: Vec<Message>,
}

/// Gathers the children of one conversation's turn and keeps each when it ends.
#[derive(Clone)]
pub(crate) struct ChildKeeper {
    sessions: Sessions,
    parent: SessionId,
    seen: Arc<Mutex<HashMap<String, Seen>>>,
}

impl ChildKeeper {
    pub(crate) fn new(sessions: Sessions, parent: SessionId) -> Self {
        Self {
            sessions,
            parent,
            seen: Arc::default(),
        }
    }

    /// Takes in one event of the child under `call`; at its end, keeps it in the background (a failure to keep it
    /// loses only the copy: the turn and its events go on).
    pub(crate) fn see(&self, call: &ToolUseId, event: &ChildEvent) {
        let ended = {
            let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
            match event {
                // A child carrying on after a message keeps the task it was first given, which titles its session.
                ChildEvent::Started { agent_type, task, .. } => {
                    let entry = seen.entry(call.as_str().to_owned()).or_default();
                    entry.agent_type.clone_from(agent_type);
                    if entry.started_at == 0 {
                        entry.started_at = now();
                    }
                    if entry.task.is_empty() {
                        entry.task.clone_from(task);
                    }
                    None
                }
                ChildEvent::Transcript(messages) => {
                    seen.entry(call.as_str().to_owned())
                        .or_default()
                        .transcript
                        .clone_from(messages);
                    None
                }
                ChildEvent::Ended { turns, usage, error } => {
                    let entry = seen.get_mut(call.as_str()).map(std::mem::take).unwrap_or_default();
                    Some((entry, *turns, *usage, error.clone()))
                }
                _ => None,
            }
        };
        let Some((entry, turns, usage, error)) = ended else {
            return;
        };
        if entry.transcript.is_empty() {
            return;
        }
        let child = KeptChild::new(
            call.as_str(),
            entry.agent_type,
            entry.task,
            ChildOutcome::from_error(error.as_deref()),
            turns,
            entry.transcript,
        )
        .with_error(error)
        // Counted as the live card counts them, so a card reads the same before and after a restart.
        .with_run(entry.started_at, usage.input_tokens, usage.output_tokens);
        let sessions = self.sessions.clone();
        let parent = self.parent.clone();
        // Kept from inside the run, a task of its own: the observer cannot wait.
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                let _ = sessions.keep_child(&parent, child).await;
            });
        }
    }
}
