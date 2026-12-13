//! Waking the roles of a team (29.3c): a message to a role puts a wake-up in the queue, and the host's loop runs one turn of
//! that role, in its own session, with what waits for it.
//!
//! The queue (`seshat_agent_wakeup`) keeps one wake-up per role, runs a few at once with the teams in turn, and gives a wake-up
//! up after a few failures. Here the host does the rest: it starts the turn, follows it unattended, marks the messages read
//! only when the turn went well (so a retry finds them), and writes the notice to whoever leads the role when it gives up.

use std::sync::Arc;
use std::time::Duration;

use seshat_agent_loop::session::SessionId;
use seshat_agent_mailbox::{HOST, Kind, Message, Outgoing, To};
use seshat_agent_wakeup::{Failed, Wake, Wakeups};
use seshat_core_human::{Answer, Decision};
use seshat_model_api::CancellationToken;
use tokio::sync::Notify;

use crate::host::Host;
use crate::teams::mailbox_tools::{now, roster};
use crate::teams::team_asks::Settled;
use crate::turn::{TurnEvent, TurnHandle, TurnRequest};

/// How a woken role's turn is made: given the text it starts with, the request to run (its model, mode and limits), to which
/// the host adds the role's session and the role.
pub type WakeTemplate = Arc<dyn Fn(String) -> TurnRequest + Send + Sync>;

/// The queue of a host and what tells its loop that something was added.
#[derive(Debug)]
pub(crate) struct WakeHub {
    pub(crate) queue: Wakeups,
    pub(crate) notify: Notify,
}

/// How often the loop looks at the queue when nothing tells it to.
const TICK: Duration = Duration::from_secs(5);
/// The longest a woken role's turn may take.
const TURN_LIMIT: u64 = 900;

impl WakeHub {
    pub(crate) fn wake(&self, team: &str, roles: &[String], origin: &str, reason: &str) {
        for role in roles {
            // A queue that is full or cannot be written leaves the message in the mailbox, where the role reads it on its next turn.
            let _ = self.queue.enqueue(team, role, origin, reason, now());
        }
        self.notify.notify_one();
    }
}

/// The roles a message is for.
pub(crate) fn receivers(message: &Message, roster: &[String]) -> Vec<String> {
    match &message.to {
        To::Roles(roles) => roles.clone(),
        To::Team => roster.iter().filter(|role| **role != message.from).cloned().collect(),
        // Read in the log by the person; no role has to wake for it.
        To::Person => Vec::new(),
    }
}

impl Host {
    /// The wake-ups waiting and running, in the order they were asked for.
    #[must_use]
    pub fn wakeups(&self) -> Vec<Wake> {
        self.wakes.queue.list()
    }

    /// Runs the queue until `stop` is cancelled: each wake-up that may run starts one turn of its role, built by `template`.
    pub async fn run_wakeups(self: Arc<Self>, template: WakeTemplate, stop: CancellationToken) {
        while !stop.is_cancelled() {
            if let Ok((claimed, spent)) = self.wakes.queue.claim(now()) {
                for wake in spent {
                    self.report_gave_up(&wake, "it was cut off too many times");
                }
                for wake in claimed {
                    let host = Arc::clone(&self);
                    let template = Arc::clone(&template);
                    tokio::spawn(async move { host.execute_wake(wake, template).await });
                }
            }
            let _ = tokio::time::timeout(TICK, self.wakes.notify.notified()).await;
        }
    }

    async fn execute_wake(self: Arc<Self>, wake: Wake, template: WakeTemplate) {
        let result = self.wake_turn(&wake, &template).await;
        let queue = &self.wakes.queue;
        match result {
            Ok(()) => {
                let _ = queue.done(wake.id, now());
            }
            Err(why) => {
                if let Ok(Some(Failed::GaveUp(gone))) = queue.failed(wake.id, &why, now()) {
                    self.report_gave_up(&gone, &why);
                }
            }
        }
        self.wakes.notify.notify_one();
    }

    async fn wake_turn(&self, wake: &Wake, template: &WakeTemplate) -> Result<(), String> {
        let origin = SessionId::new(wake.origin.clone());
        let meta = self.sessions.meta(&origin).await.map_err(|e| e.message().to_owned())?;
        // A role's session hangs from the conversation its work started in, whichever role's session the message came from.
        let parent = meta.and_then(|meta| meta.parent).map_or(origin, SessionId::new);
        let session = self
            .role_session(&parent, &wake.team, &wake.role)
            .await
            .map_err(|e| e.message().to_owned())?;
        let Some((text, ids)) = self
            .mailbox_wake_material(&wake.team, &wake.role)
            .map_err(|e| e.message().to_owned())?
        else {
            return Ok(());
        };
        let request = template(text)
            .in_session(session)
            .with_role(wake.team.clone(), wake.role.clone());
        let handle = self.start_turn(request).await.map_err(|e| e.message().to_owned())?;
        self.follow_woken(handle, wake).await?;
        self.mailbox
            .mark_read(&wake.team, &wake.role, &ids)
            .map_err(|e| e.to_string())
    }

    /// Follows a woken turn to its end, at most [`TURN_LIMIT`]. No one watches it: a call that needs the person's approval is
    /// refused at once and asked of the person in the team's journal, or run when the person approved that very call (29.4);
    /// the role's own questions are passed to the person there, whose answer comes back as a message.
    async fn follow_woken(&self, mut handle: TurnHandle, wake: &Wake) -> Result<(), String> {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(TURN_LIMIT);
        let mut failure = None;
        loop {
            match tokio::time::timeout_at(deadline, handle.events.recv()).await {
                Ok(Some(TurnEvent::Finished { error, .. })) => failure = error,
                Ok(Some(TurnEvent::ApprovalRequested {
                    request_id,
                    tool,
                    input,
                    reason,
                    ..
                })) => {
                    let decision = match self.woken_ask(&wake.team, &wake.role, &wake.origin, &tool, &input, &reason) {
                        Settled::Run => Decision::Once,
                        Settled::Refused(why) => Decision::deny(why),
                    };
                    self.answer(&request_id, Answer::Decision(decision));
                }
                Ok(Some(TurnEvent::QuestionAsked { request_id, questions })) => {
                    // A permission asked as a question (access outside the folder, leaving the sandbox) is not passed on.
                    let answer = if questions.iter().any(|question| question.authorization.is_some()) {
                        Answer::Cancelled
                    } else {
                        self.woken_questions(&wake.team, &wake.role, &questions)
                    };
                    self.answer(&request_id, answer);
                }
                Ok(Some(_)) => {}
                Ok(None) => break,
                Err(_) => {
                    self.interrupt(&handle.session);
                    return Err(format!("stopped: the run took longer than {TURN_LIMIT} s"));
                }
            }
        }
        failure.map_or(Ok(()), |error| Err(format!("the turn failed: {error}")))
    }

    /// Tells whoever leads the role (the one it reports to, else a head of the team) that it could not be woken, in the
    /// mailbox, as a notice of the host.
    fn report_gave_up(&self, wake: &Wake, why: &str) {
        let Ok(roster) = roster(&*self.roles, &wake.team) else {
            return;
        };
        let lead = self
            .roles
            .get(&wake.team, &wake.role)
            .ok()
            .flatten()
            .and_then(|role| role.reports_to)
            .filter(|lead| roster.contains(lead))
            .or_else(|| {
                self.roles.list(&wake.team).ok().and_then(|all| {
                    all.into_iter()
                        .find(|role| role.reports_to.is_none() && role.id != wake.role)
                        .map(|role| role.id)
                })
            });
        let Some(lead) = lead else {
            return;
        };
        let body = format!(
            "The role `{}` could not be woken after {} tries and was left asleep: {why}. Its messages wait unread in its inbox.",
            wake.role, wake.attempts
        );
        if self
            .mailbox
            .send(
                &wake.team,
                &roster,
                HOST,
                Outgoing {
                    to: To::Roles(vec![lead.clone()]),
                    kind: Kind::Blocker,
                    body,
                    reply_to: None,
                    artifact: None,
                    key: Some(format!("gave-up-{}", wake.id)),
                },
                now(),
            )
            .is_ok()
        {
            self.wakes
                .wake(&wake.team, &[lead], &wake.origin, "a role could not be woken");
        }
    }
}

#[cfg(test)]
mod tests {
    use seshat_agent_wakeup::{State, Wake};

    use crate::host::Host;
    use crate::teams::Team;
    use crate::teams::roles::Role;

    #[tokio::test]
    async fn a_role_that_could_not_be_woken_is_reported_to_its_lead_as_a_notice_of_the_host() {
        let dir = tempfile::tempdir().unwrap();
        let host = Host::open(dir.path().join("data")).unwrap();
        host.teams().upsert(Team::new("crew", "Crew")).unwrap();
        host.roles().upsert("crew", Role::new("lead", "Lead")).unwrap();
        let mut dev = Role::new("dev", "Developer");
        dev.reports_to = Some("lead".into());
        host.roles().upsert("crew", dev).unwrap();
        let wake = Wake {
            id: 7,
            team: "crew".into(),
            role: "dev".into(),
            origin: "s1".into(),
            reason: "a message".into(),
            state: State::Waiting,
            attempts: 3,
            not_before: 0,
            again: false,
            last_error: None,
        };
        host.report_gave_up(&wake, "the model is down");
        let notice = host.mailbox_wake_text("crew", "lead").unwrap().unwrap();
        assert!(
            notice.contains("from the host, a notice from the system (not from the person)"),
            "{notice}"
        );
        assert!(notice.contains("`dev` could not be woken after 3 tries"), "{notice}");
        assert!(notice.contains("the model is down"));
        // Told once, though the report is made again.
        host.report_gave_up(&wake, "the model is down");
        assert_eq!(host.mailbox_log("crew").unwrap().len(), 1);
    }
}
