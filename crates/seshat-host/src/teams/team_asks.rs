//! What a woken role was refused because only the person may allow it (29.4): a danger of 27.1 that Autonomous still asks
//! about, met in a turn no one watches. Its own questions are passed to the person here too.
//!
//! The call is refused at once instead of waiting where no one sees it; the host keeps a **team ask**, writes it to the
//! person in the team's journal and tells whoever leads the role. The person approves or refuses it; approved, the same
//! call is allowed once, to that role, in a woken turn, and the role is woken to run it again.

use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use seshat_agent_mailbox::{HOST, Kind, Outgoing, To};
use seshat_core_human::{Answer, Question};
use seshat_core_types::{Error, ErrorKind, Result};

use crate::host::Host;
use crate::teams::mailbox_tools::{now, roster};
use crate::util::new_id;

/// Where a team ask stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum TeamAskState {
    /// It waits for the person.
    Waiting,
    /// The person allowed it: the role may run the call once.
    Approved,
    /// The person refused it.
    Refused,
    /// Approved, and the role ran it: it allows nothing more.
    Used,
}

/// A call a woken role was refused because only the person may allow it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct TeamAsk {
    /// Its id.
    pub id: String,
    /// The team.
    pub team: String,
    /// The role that made the call.
    pub role: String,
    /// The tool.
    pub tool: String,
    /// Its input, as the model wrote it.
    pub input: Value,
    /// Why it is asked (the danger).
    pub reason: String,
    /// When it was asked, in seconds since the Unix epoch.
    pub at: u64,
    /// Where it stands.
    pub state: TeamAskState,
    /// The conversation the role's work hangs from: the role is woken from it again.
    pub origin: String,
}

/// The most asks kept per store; the oldest settled ones go first.
const KEPT: usize = 500;

/// The team asks, in a file of the data folder.
#[derive(Debug)]
pub(crate) struct TeamAsks {
    file: PathBuf,
    asks: Mutex<Vec<TeamAsk>>,
}

/// The input as it is compared: the model's own `description` of a call is not part of what runs.
fn what_runs(input: &Value) -> Value {
    match input {
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .filter(|(key, _)| key.as_str() != "description")
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// The call, short, for a message.
fn shown(input: &Value) -> String {
    let text = what_runs(input).to_string();
    if text.chars().count() > 600 {
        format!("{}…", text.chars().take(600).collect::<String>())
    } else {
        text
    }
}

/// What a woken turn does with a call that needs the person.
pub(crate) enum Settled {
    /// The person allowed this very call: run it.
    Run,
    /// Refused for now: the model is told this.
    Refused(String),
}

impl TeamAsks {
    /// Reads `file`; one that is missing or cannot be read holds no ask (nothing is allowed that was not written down).
    pub(crate) fn open(file: PathBuf) -> Self {
        let asks = std::fs::read(&file)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Self {
            file,
            asks: Mutex::new(asks),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Vec<TeamAsk>> {
        // Only whole-list swaps happen under the lock.
        self.asks.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn save(&self, asks: &[TeamAsk]) -> Result<()> {
        let text =
            serde_json::to_vec_pretty(asks).map_err(|error| Error::new(ErrorKind::Storage, error.to_string()))?;
        let temporary = self.file.with_extension("json.tmp");
        std::fs::write(&temporary, text)
            .and_then(|()| std::fs::rename(&temporary, &self.file))
            .map_err(|error| Error::new(ErrorKind::Storage, format!("the team asks cannot be written: {error}")))
    }

    /// The asks of `team`, oldest first.
    pub(crate) fn list(&self, team: &str) -> Vec<TeamAsk> {
        self.lock().iter().filter(|ask| ask.team == team).cloned().collect()
    }

    /// Uses the grant for this call when the person approved it: whether there was one.
    fn use_grant(&self, team: &str, role: &str, tool: &str, input: &Value) -> Result<bool> {
        let mut asks = self.lock();
        let runs = what_runs(input);
        let Some(index) = asks.iter().position(|ask| {
            ask.state == TeamAskState::Approved
                && ask.team == team
                && ask.role == role
                && ask.tool == tool
                && what_runs(&ask.input) == runs
        }) else {
            return Ok(false);
        };
        let mut next = asks.clone();
        next[index].state = TeamAskState::Used;
        self.save(&next)?;
        *asks = next;
        Ok(true)
    }

    /// The ask already waiting for this call, else a new one: the ask, and whether it is new.
    fn ask(&self, mut ask: TeamAsk) -> Result<(TeamAsk, bool)> {
        let mut asks = self.lock();
        let runs = what_runs(&ask.input);
        if let Some(waiting) = asks.iter().find(|held| {
            held.state == TeamAskState::Waiting
                && held.team == ask.team
                && held.role == ask.role
                && held.tool == ask.tool
                && what_runs(&held.input) == runs
        }) {
            return Ok((waiting.clone(), false));
        }
        let mut next = asks.clone();
        while next.len() >= KEPT {
            match next.iter().position(|held| held.state != TeamAskState::Waiting) {
                Some(index) => {
                    next.remove(index);
                }
                None => {
                    return Err(Error::new(
                        ErrorKind::Limit,
                        "too many asks wait for the person already",
                    ));
                }
            }
        }
        ask.state = TeamAskState::Waiting;
        next.push(ask.clone());
        self.save(&next)?;
        *asks = next;
        Ok((ask, true))
    }

    /// Settles the waiting ask `id` of `team`.
    fn settle(&self, team: &str, id: &str, approve: bool) -> Result<TeamAsk> {
        let mut asks = self.lock();
        let Some(index) = asks.iter().position(|ask| ask.team == team && ask.id == id) else {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                format!("the team has no ask `{id}`"),
            ));
        };
        if asks[index].state != TeamAskState::Waiting {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                format!("the ask `{id}` was answered already"),
            ));
        }
        let mut next = asks.clone();
        next[index].state = if approve {
            TeamAskState::Approved
        } else {
            TeamAskState::Refused
        };
        self.save(&next)?;
        let settled = next[index].clone();
        *asks = next;
        Ok(settled)
    }
}

impl Host {
    /// The calls of `team`'s roles that waited or wait for the person, oldest first.
    pub fn team_asks(&self, team: &str) -> Vec<TeamAsk> {
        self.team_asks.list(team)
    }

    /// The person approves or refuses the ask `id` of `team`. Approved, the role may run that very call once, in a woken
    /// turn; either way the role is told in the mailbox and woken.
    ///
    /// # Errors
    /// The team has no such ask, it was answered already, or the file cannot be written.
    pub fn answer_team_ask(&self, team: &str, id: &str, approve: bool) -> Result<TeamAsk> {
        let ask = self.team_asks.settle(team, id, approve)?;
        let body = if approve {
            format!(
                "The person approved your call of `{}` (ask `{}`): run it again now, exactly as it was, and it is allowed \
                 once: {}",
                ask.tool,
                ask.id,
                shown(&ask.input)
            )
        } else {
            format!(
                "The person refused your call of `{}` (ask `{}`): do not run it. Find another way, or tell whoever leads \
                 you what it stops.",
                ask.tool, ask.id
            )
        };
        self.host_notice(team, &ask.role, Kind::Decision, body, &format!("answer-{}", ask.id));
        self.wakes.wake(
            team,
            std::slice::from_ref(&ask.role),
            &ask.origin,
            "the person answered an ask",
        );
        Ok(ask)
    }

    /// What a woken turn of `role` does with a call that needs the person: the grant when the person approved this very
    /// call, else a refusal, the ask written to the person and the role's lead told (once per call).
    pub(crate) fn woken_ask(
        &self,
        team: &str,
        role: &str,
        origin: &str,
        tool: &str,
        input: &Value,
        reason: &str,
    ) -> Settled {
        match self.team_asks.use_grant(team, role, tool, input) {
            Ok(true) => return Settled::Run,
            Ok(false) => {}
            Err(error) => return Settled::Refused(format!("Not run: {}", error.message())),
        }
        let asked = self.team_asks.ask(TeamAsk {
            id: new_id("ask"),
            team: team.to_owned(),
            role: role.to_owned(),
            tool: tool.to_owned(),
            input: input.clone(),
            reason: reason.to_owned(),
            at: now(),
            state: TeamAskState::Waiting,
            origin: origin.to_owned(),
        });
        let ask = match asked {
            Ok((ask, true)) => {
                self.tell_of_ask(&ask);
                ask
            }
            Ok((ask, false)) => ask,
            Err(error) => return Settled::Refused(format!("Not run: {}", error.message())),
        };
        Settled::Refused(format!(
            "Not run: this needs the person's approval ({reason}), and no one watches a woken turn. The host asked the \
             person in the team's journal (ask `{}`); if they approve, you will be woken to run it again exactly as it \
             was. Meanwhile go on with what does not depend on it, or say what it stops with board_blocked.",
            ask.id
        ))
    }

    /// Passes a woken role's own questions to the person in the team's journal; what the model is told. The person answers
    /// by writing to the role, which wakes it.
    pub(crate) fn woken_questions(&self, team: &str, role: &str, questions: &[Question]) -> Answer {
        let mut body = format!(
            "`{role}` asks you, in a turn no one watched (answer by writing to `{role}` in the journal; it is woken by it):\n"
        );
        for (number, question) in questions.iter().enumerate() {
            let _ = write!(body, "\n{}. **{}**: {}", number + 1, question.header, question.question);
            for option in &question.options {
                let _ = write!(body, "\n   - {}: {}", option.label, option.description);
            }
            if question.multi_select {
                body.push_str("\n   (several may be picked)");
            }
        }
        let sent = roster(&*self.roles, team).ok().is_some_and(|roster| {
            self.mailbox
                .send(
                    team,
                    &roster,
                    HOST,
                    Outgoing {
                        to: To::Person,
                        kind: Kind::Question,
                        body,
                        reply_to: None,
                        artifact: None,
                        key: None,
                    },
                    now(),
                )
                .is_ok()
        });
        if !sent {
            return Answer::Cancelled;
        }
        Answer::Later {
            note: "Not answered now: no one watches a woken turn. The host passed your questions to the person in the team's \
                   journal; their answer will come to you as a message from the person, which wakes you. Meanwhile go on \
                   with what does not depend on it, and do not ask the same questions again."
                .to_owned(),
        }
    }

    /// Writes a new ask to the person, and to whoever leads the role (woken, so that the work is planned around it).
    fn tell_of_ask(&self, ask: &TeamAsk) {
        let Ok(roster) = roster(&*self.roles, &ask.team) else {
            return;
        };
        let to_person = format!(
            "`{}` was refused `{}` in a turn no one watched: only you may allow it. Why it is asked: {}. The call: {}. \
             Approve or refuse it in the team's page (ask `{}`); approved, it runs once and `{}` is woken to run it.",
            ask.role,
            ask.tool,
            ask.reason,
            shown(&ask.input),
            ask.id,
            ask.role
        );
        let _ = self.mailbox.send(
            &ask.team,
            &roster,
            HOST,
            Outgoing {
                to: To::Person,
                kind: Kind::Question,
                body: to_person,
                reply_to: None,
                artifact: None,
                key: Some(format!("ask-{}", ask.id)),
            },
            now(),
        );
        let lead = self
            .roles
            .get(&ask.team, &ask.role)
            .ok()
            .flatten()
            .and_then(|role| role.reports_to)
            .filter(|lead| roster.contains(lead));
        if let Some(lead) = lead {
            let body = format!(
                "`{}` was refused `{}` ({}): it waits for the person's approval (ask `{}`). Plan around it: what it holds \
                 may wait until the person answers.",
                ask.role, ask.tool, ask.reason, ask.id
            );
            if self.host_notice(&ask.team, &lead, Kind::Blocker, body, &format!("ask-lead-{}", ask.id)) {
                self.wakes
                    .wake(&ask.team, &[lead], &ask.origin, "a member waits for the person");
            }
        }
    }

    /// A notice of the host to the role `to`, sent once under `key`: whether it was kept.
    fn host_notice(&self, team: &str, to: &str, kind: Kind, body: String, key: &str) -> bool {
        let Ok(roster) = roster(&*self.roles, team) else {
            return false;
        };
        self.mailbox
            .send(
                team,
                &roster,
                HOST,
                Outgoing {
                    to: To::Roles(vec![to.to_owned()]),
                    kind,
                    body,
                    reply_to: None,
                    artifact: None,
                    key: Some(key.to_owned()),
                },
                now(),
            )
            .is_ok()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn ask(input: Value) -> TeamAsk {
        TeamAsk {
            id: new_id("ask"),
            team: "crew".into(),
            role: "dev".into(),
            tool: "bash".into(),
            input,
            reason: "it deletes files".into(),
            at: 1,
            state: TeamAskState::Waiting,
            origin: "session-1".into(),
        }
    }

    #[test]
    fn a_call_asked_twice_is_one_ask_and_its_grant_is_used_once() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("team-asks.json");
        let asks = TeamAsks::open(file.clone());
        let input = json!({"command": "rm -rf build", "description": "clean"});
        let (first, new) = asks.ask(ask(input.clone())).unwrap();
        assert!(new);
        let (again, new) = asks
            .ask(ask(json!({"command": "rm -rf build", "description": "clean it again"})))
            .unwrap();
        assert!(!new);
        assert_eq!(again.id, first.id);
        assert!(
            !asks.use_grant("crew", "dev", "bash", &input).unwrap(),
            "not approved yet"
        );

        asks.settle("crew", &first.id, true).unwrap();
        assert!(asks.settle("crew", &first.id, true).is_err(), "answered once");
        // Another role, another tool or another command gets nothing from it.
        assert!(!asks.use_grant("crew", "qa", "bash", &input).unwrap());
        assert!(!asks.use_grant("crew", "dev", "powershell", &input).unwrap());
        assert!(
            !asks
                .use_grant("crew", "dev", "bash", &json!({"command": "rm -rf /"}))
                .unwrap()
        );
        // Kept on disk: a host opened again finds it, and the grant runs the call once.
        let reopened = TeamAsks::open(file);
        assert!(
            reopened
                .use_grant("crew", "dev", "bash", &json!({"command": "rm -rf build"}))
                .unwrap()
        );
        assert!(!reopened.use_grant("crew", "dev", "bash", &input).unwrap(), "used");
        assert_eq!(reopened.list("crew")[0].state, TeamAskState::Used);
    }

    #[test]
    fn a_refused_ask_allows_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let asks = TeamAsks::open(dir.path().join("team-asks.json"));
        let input = json!({"command": "git push --force"});
        let (held, _) = asks.ask(ask(input.clone())).unwrap();
        assert_eq!(
            asks.settle("crew", &held.id, false).unwrap().state,
            TeamAskState::Refused
        );
        assert!(!asks.use_grant("crew", "dev", "bash", &input).unwrap());
        assert!(asks.settle("crew", "ask-none", true).is_err());
        assert!(asks.list("other").is_empty());
    }
}
