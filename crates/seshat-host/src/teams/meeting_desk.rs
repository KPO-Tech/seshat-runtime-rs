//! The meetings of a team as the host runs them (29.5): a meeting called wakes the roles invited, the last of them to speak wakes
//! the moderator, a meeting that ends with a decision puts it on the project's board, and one a role closes is reported to the
//! person in the team's journal.
//!
//! The record and its rules are `seshat_agent_meetings::Meetings`; the notices are mailbox messages (`meeting_invite`,
//! `decision`), so that a role learns of a meeting the way it learns of anything: it is woken with what waits for it. The roles
//! reach the desk through the tools of `meeting_tools`, the person through the routes of `seshat-serve`.

use std::fmt::Write as _;
use std::sync::Arc;

use seshat_agent_mailbox::{HOST, Kind, Mailbox, Outgoing, To};
use seshat_agent_meetings::{Meeting, Meetings, NewMeeting};

use crate::host::Host;
use crate::project::board::{Boards, Column, Mover, NewCard};
use crate::teams::Teams;
use crate::teams::mailbox_tools::{now, roster};
use crate::teams::roles::Roles;
use crate::teams::wake::WakeHub;

/// What the meetings of the teams are made of.
pub(crate) struct MeetingDesk {
    pub(crate) meetings: Arc<Meetings>,
    pub(crate) mailbox: Arc<Mailbox>,
    pub(crate) roles: Arc<dyn Roles>,
    pub(crate) teams: Arc<dyn Teams>,
    pub(crate) boards: Arc<dyn Boards>,
    pub(crate) wakes: Arc<WakeHub>,
}

/// What came of closing a meeting.
pub(crate) struct Closed {
    pub(crate) meeting: Meeting,
    /// The card written on the board for its decision, if there was a decision and the team has a project.
    pub(crate) card: Option<String>,
}

impl MeetingDesk {
    /// Tells `to` (a list of roles of `team`) something as `from`, once for the same `key`, and wakes them.
    fn tell(&self, at: (&str, &str, &str), to: Vec<String>, kind: Kind, body: String, key: String) {
        let (origin, team, from) = at;
        let to: Vec<String> = to.into_iter().filter(|role| role != from).collect();
        if to.is_empty() {
            return;
        }
        let Ok(roster) = roster(&*self.roles, team) else { return };
        let sent = self.mailbox.send(
            team,
            &roster,
            from,
            Outgoing {
                to: To::Roles(to),
                kind,
                body,
                reply_to: None,
                artifact: None,
                key: Some(key),
            },
            now(),
        );
        // A notice that cannot be sent (a flood stop, a full inbox) does not undo the meeting: the roles find it by reading.
        if let Ok(message) = sent {
            self.wakes.wake(
                team,
                &crate::teams::wake::receivers(&message, &roster),
                origin,
                "a meeting",
            );
        }
    }

    /// Calls a meeting as `by` (a role, or the person) and invites its roles.
    pub(crate) fn create(&self, origin: &str, team: &str, by: &str, new: &NewMeeting) -> Result<Meeting, String> {
        let roster = roster(&*self.roles, team)?;
        let meeting = self
            .meetings
            .create(team, &roster, by, new, now())
            .map_err(|error| error.to_string())?;
        let mut invited = meeting.participants.clone();
        if !invited.contains(&meeting.moderator) {
            invited.push(meeting.moderator.clone());
        }
        self.tell(
            (origin, team, by),
            invited,
            Kind::MeetingInvite,
            format!(
                "You are invited to meeting `{}` ({}), moderated by `{}`. Agenda: {}\nSay your part with meeting_say \
                 (at most {} time(s)); read it all with meeting_read.",
                meeting.id, meeting.title, meeting.moderator, meeting.agenda, meeting.turn_limit
            ),
            format!("meeting-{}", meeting.id),
        );
        Ok(meeting)
    }

    /// `role` says its part; the moderator is woken once everyone has spoken, or the budget is spent.
    pub(crate) fn say(&self, origin: &str, team: &str, id: &str, role: &str, text: &str) -> Result<Meeting, String> {
        let meeting = self
            .meetings
            .say(team, id, role, text, now())
            .map_err(|error| error.to_string())?;
        if meeting.ready() {
            self.tell(
                (origin, team, role),
                vec![meeting.moderator.clone()],
                Kind::Message,
                format!(
                    "Everyone invited to meeting `{}` ({}) has spoken, or its budget is spent: read it with meeting_read \
                     and close it with meeting_close, with the minutes and the decision if there is one.",
                    meeting.id, meeting.title
                ),
                format!("meeting-ready-{}", meeting.id),
            );
        }
        Ok(meeting)
    }

    /// Closes the meeting as `by` (its moderator, or the person). A decision goes to the invited and onto the board.
    pub(crate) fn close(
        &self,
        origin: &str,
        team: &str,
        id: &str,
        by: &str,
        minutes: &str,
        decision: Option<&str>,
    ) -> Result<Closed, String> {
        let meeting = self
            .meetings
            .close(team, id, by, minutes, decision, now())
            .map_err(|error| error.to_string())?;
        let mut card = None;
        if let Some(decision) = &meeting.decision {
            let mut told = meeting.participants.clone();
            if !told.contains(&meeting.moderator) {
                told.push(meeting.moderator.clone());
            }
            self.tell(
                (origin, team, by),
                told,
                Kind::Decision,
                format!("Meeting `{}` ({}) decided: {decision}", meeting.id, meeting.title),
                format!("meeting-decision-{}", meeting.id),
            );
            card = self.write_to_board(team, &meeting, decision, by);
        }
        if by != seshat_agent_meetings::PERSON {
            self.report_to_person(team, &meeting, card.as_deref());
        }
        Ok(Closed { meeting, card })
    }

    /// Writes a meeting a role closed to the person in the team's journal: the title, who closed it, the minutes, the
    /// decision and its card. The person reads the team there.
    fn report_to_person(&self, team: &str, meeting: &Meeting, card: Option<&str>) {
        let Ok(roster) = roster(&*self.roles, team) else { return };
        let mut body = format!(
            "Meeting `{}` ({}) was closed by `{}`.\n\n**Minutes:** {}",
            meeting.id,
            meeting.title,
            meeting.closed_by.as_deref().unwrap_or("?"),
            meeting.minutes.as_deref().unwrap_or("")
        );
        match (&meeting.decision, card) {
            (Some(decision), Some(card)) => {
                let _ = write!(
                    body,
                    "\n\n**Decision:** {decision}\n\nIt is on the board as the card `{card}`."
                );
            }
            (Some(decision), None) => {
                let _ = write!(body, "\n\n**Decision:** {decision}");
            }
            (None, _) => body.push_str("\n\nNo decision was taken."),
        }
        // A report that cannot be written (a full log) leaves the minutes in the meeting, where the person reads them.
        let _ = self.mailbox.send(
            team,
            &roster,
            HOST,
            Outgoing {
                to: To::Person,
                kind: Kind::Report,
                body,
                reply_to: None,
                artifact: None,
                key: Some(format!("meeting-closed-{}", meeting.id)),
            },
            now(),
        );
    }

    /// Writes the decision as a card to do on the board of the team's project, if it has one.
    fn write_to_board(&self, team: &str, meeting: &Meeting, decision: &str, by: &str) -> Option<String> {
        let project = self.teams.get(team).ok().flatten()?.project?;
        let title: String = decision.lines().next().unwrap_or(decision).chars().take(100).collect();
        let by = if by == seshat_agent_meetings::PERSON {
            Mover::Person
        } else {
            Mover::Agent
        };
        self.boards
            .add(
                &project,
                NewCard {
                    title: format!("Decision: {title}"),
                    text: format!(
                        "{decision}\n\nDecided in meeting `{}` ({}) of the team `{team}`.",
                        meeting.id, meeting.title
                    ),
                    column: Column::Todo,
                    ..NewCard::default()
                },
                by,
            )
            .ok()
            .map(|card| card.id)
    }
}

impl Host {
    /// The desk of meetings, made of what the host holds now (the teams, roles and boards may be replaced after it opens).
    pub(crate) fn meeting_desk(&self) -> Arc<MeetingDesk> {
        Arc::new(MeetingDesk {
            meetings: Arc::clone(&self.meetings),
            mailbox: Arc::clone(&self.mailbox),
            roles: Arc::clone(&self.roles),
            teams: Arc::clone(&self.teams),
            boards: Arc::clone(&self.boards),
            wakes: Arc::clone(&self.wakes),
        })
    }

    /// Every meeting of the team, in the order they were called: what the person reads, minutes included.
    ///
    /// # Errors
    /// The team's name is not plain, or the file cannot be read.
    pub fn meetings_list(&self, team: &str) -> seshat_core_types::Result<Vec<Meeting>> {
        self.meetings
            .list(team)
            .map_err(|error| crate::util::invalid(error.to_string()))
    }

    /// One meeting.
    ///
    /// # Errors
    /// There is no such meeting, or the file cannot be read.
    pub fn meeting_get(&self, team: &str, id: &str) -> seshat_core_types::Result<Meeting> {
        self.meetings
            .get(team, id)
            .map_err(|error| crate::util::invalid(error.to_string()))
    }

    /// The person calls a meeting, from the conversation `origin`; the roles invited are woken.
    ///
    /// # Errors
    /// A field is refused (see the meetings' limits), or a role is not of the team.
    pub fn meeting_call(
        &self,
        origin: &seshat_agent_loop::session::SessionId,
        team: &str,
        new: &NewMeeting,
    ) -> seshat_core_types::Result<Meeting> {
        self.meeting_desk()
            .create(origin.as_str(), team, seshat_agent_meetings::PERSON, new)
            .map_err(crate::util::invalid)
    }

    /// The person closes a meeting with its minutes and, if there is one, its decision (written to the board).
    ///
    /// # Errors
    /// There is no such meeting, it is closed, or the minutes are refused.
    pub fn meeting_end(
        &self,
        origin: &seshat_agent_loop::session::SessionId,
        team: &str,
        id: &str,
        minutes: &str,
        decision: Option<&str>,
    ) -> seshat_core_types::Result<Meeting> {
        self.meeting_desk()
            .close(
                origin.as_str(),
                team,
                id,
                seshat_agent_meetings::PERSON,
                minutes,
                decision,
            )
            .map(|closed| closed.meeting)
            .map_err(crate::util::invalid)
    }
}
