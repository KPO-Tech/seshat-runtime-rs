//! The tools a role uses to share the project's board with its team (29.4): give a card to a role, take one, say it is stuck.
//!
//! The board is `Boards`, the mailbox is `seshat_agent_mailbox::Mailbox`; here a tool only names the project, the team and the
//! role from the turn (the model cannot say who it is), and keeps the habits of a team: a card has one holder, a role holds one
//! card in progress at a time, and what blocks a role goes to the heads of the team as a message of its own kind.

use std::sync::Arc;

use serde::Deserialize;
use serde_json::{Value, json};
use seshat_agent_mailbox::{Kind, Mailbox, Outgoing, To};
use seshat_agent_tools::{Tool, ToolContext, ToolFuture, ToolOutput};
use seshat_core_types::ToolSpec;

use crate::project::board::{Boards, Card, CardChange, Column, Mover};
use crate::teams::mailbox_tools::{now, roster};
use crate::teams::roles::Roles;

const ASSIGN: &str = "board_assign";
const CLAIM: &str = "board_claim";
const BLOCKED: &str = "board_blocked";

#[derive(Clone, Copy)]
enum Which {
    Assign,
    Claim,
    Blocked,
}

struct TeamBoardTool {
    spec: ToolSpec,
    which: Which,
    boards: Arc<dyn Boards>,
    roles: Arc<dyn Roles>,
    mailbox: Arc<Mailbox>,
    wakes: Arc<crate::teams::wake::WakeHub>,
    /// The session of the turn: where a woken role's session is linked from.
    origin: String,
    project: String,
    team: String,
    role: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AssignArgs {
    card: String,
    /// The role's id; empty takes the card off its holder.
    role: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ClaimArgs {
    card: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct BlockedArgs {
    card: String,
    text: String,
}

/// The tools of a role of `team` on the board of `project`; `at` names the project, the team and the role.
pub(crate) fn tools(
    boards: &Arc<dyn Boards>,
    roles: &Arc<dyn Roles>,
    mailbox: &Arc<Mailbox>,
    wakes: &Arc<crate::teams::wake::WakeHub>,
    origin: &str,
    at: (&str, &str, &str),
) -> Vec<Arc<dyn Tool>> {
    let (project, team, role) = at;
    let card = json!({"type": "string", "description": "The card's id, as board_read gives it."});
    [
        (
            Which::Assign,
            ASSIGN,
            "Give a card of the project's board to a role of your team (`role` is its id; empty takes the card off its \
             holder). A card that another role already holds is reassigned only by a head of the team. It does not move \
             the card: the one who has it moves it when it begins."
                .to_owned(),
            json!({
                "type": "object",
                "properties": {"card": card, "role": {"type": "string", "description": "A role's id; empty for none."}},
                "required": ["card", "role"],
                "additionalProperties": false
            }),
        ),
        (
            Which::Claim,
            CLAIM,
            "Take a card for yourself and begin it: it becomes yours and goes to `doing`. You hold one card in progress at a \
             time: finish or hand back the one you have first. A card held by another role cannot be taken."
                .to_owned(),
            json!({
                "type": "object",
                "properties": {"card": card},
                "required": ["card"],
                "additionalProperties": false
            }),
        ),
        (
            Which::Blocked,
            BLOCKED,
            "Say that a card is stuck and why: a blocker is sent to the heads of your team, who are woken to settle it. The \
             card stays where it is. Say what you need, not only that you are stuck."
                .to_owned(),
            json!({
                "type": "object",
                "properties": {"card": card, "text": {"type": "string", "description": "What blocks you and what you need."}},
                "required": ["card", "text"],
                "additionalProperties": false
            }),
        ),
    ]
    .into_iter()
    .map(|(which, name, description, schema)| {
        Arc::new(TeamBoardTool {
            spec: ToolSpec::new(name, description, schema),
            which,
            boards: Arc::clone(boards),
            roles: Arc::clone(roles),
            mailbox: Arc::clone(mailbox),
            wakes: Arc::clone(wakes),
            origin: origin.to_owned(),
            project: project.to_owned(),
            team: team.to_owned(),
            role: role.to_owned(),
        }) as Arc<dyn Tool>
    })
    .collect()
}

fn arguments<A: serde::de::DeserializeOwned>(input: Value) -> Result<A, String> {
    serde_json::from_value(input).map_err(|error| format!("the arguments are not valid: {error}"))
}

impl Tool for TeamBoardTool {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    fn read_only(&self) -> bool {
        false
    }

    fn call<'a>(&'a self, input: Value, _ctx: &'a ToolContext) -> ToolFuture<'a> {
        Box::pin(async move {
            let answered = match self.which {
                Which::Assign => arguments(input).and_then(|args| self.assign(&args)),
                Which::Claim => arguments(input).and_then(|args| self.claim(&args)),
                Which::Blocked => arguments(input).and_then(|args| self.blocked(&args)),
            };
            match answered {
                Ok(text) => ToolOutput::text(text),
                Err(refused) => ToolOutput::error(refused),
            }
        })
    }
}

impl TeamBoardTool {
    fn cards(&self) -> Result<Vec<Card>, String> {
        self.boards
            .cards(&self.project)
            .map_err(|error| error.message().to_owned())
    }

    fn card(&self, id: &str) -> Result<Card, String> {
        self.cards()?
            .into_iter()
            .find(|card| card.id == id)
            .ok_or_else(|| format!("there is no card `{id}` on this board: read the board for the ids"))
    }

    /// Whether this role heads the team: it reports to no one.
    fn is_head(&self) -> bool {
        self.roles
            .get(&self.team, &self.role)
            .ok()
            .flatten()
            .is_some_and(|role| role.reports_to.is_none())
    }

    fn set_assignee(&self, card: &str, role: &str) -> Result<Card, String> {
        let change = CardChange {
            assignee: Some(role.to_owned()),
            ..CardChange::default()
        };
        self.boards
            .change(&self.project, card, change)
            .map_err(|error| error.message().to_owned())?
            .ok_or_else(|| format!("there is no card `{card}` on this board"))
    }

    fn assign(&self, args: &AssignArgs) -> Result<String, String> {
        let card = self.card(&args.card)?;
        let to = args.role.trim();
        if !to.is_empty() && !roster(&*self.roles, &self.team)?.iter().any(|id| id == to) {
            return Err(format!("the team has no role `{to}`"));
        }
        if card.column == Column::Done {
            return Err(format!("`{}` is done: nobody has it any more", card.id));
        }
        if let Some(holder) = card.assignee.as_deref()
            && holder != to
            && holder != self.role
            && !self.is_head()
        {
            return Err(format!(
                "`{}` is held by `{holder}`: only a head of the team takes it from them",
                card.id
            ));
        }
        let card = self.set_assignee(&args.card, to)?;
        Ok(match card.assignee {
            Some(holder) => format!("`{}` is now held by `{holder}`.", card.id),
            None => format!("`{}` is held by nobody now.", card.id),
        })
    }

    fn claim(&self, args: &ClaimArgs) -> Result<String, String> {
        let card = self.card(&args.card)?;
        if card.column == Column::Done {
            return Err(format!("`{}` is done", card.id));
        }
        if let Some(holder) = card.assignee.as_deref()
            && holder != self.role
        {
            return Err(format!(
                "`{}` is held by `{holder}`: ask them or a head of the team",
                card.id
            ));
        }
        if let Some(other) = self.cards()?.into_iter().find(|other| {
            other.id != card.id
                && other.column == Column::Doing
                && other.assignee.as_deref() == Some(self.role.as_str())
        }) {
            return Err(format!(
                "you already work on `{}` ({}): finish it or hand it back before taking another",
                other.id, other.title
            ));
        }
        self.set_assignee(&card.id, &self.role)?;
        if card.column != Column::Doing {
            self.boards
                .move_card(&self.project, &card.id, Column::Doing, None, Mover::Agent)
                .map_err(|error| error.message().to_owned())?;
        }
        Ok(format!("`{}` ({}) is yours and in progress.", card.id, card.title))
    }

    fn blocked(&self, args: &BlockedArgs) -> Result<String, String> {
        let card = self.card(&args.card)?;
        let all = self.roles.list(&self.team).map_err(|error| error.to_string())?;
        let roster: Vec<String> = all.iter().map(|role| role.id.clone()).collect();
        let heads: Vec<String> = all
            .iter()
            .filter(|role| role.reports_to.is_none() && role.id != self.role)
            .map(|role| role.id.clone())
            .collect();
        if heads.is_empty() {
            return Err("no other head in your team to tell: say it in your report to the person".to_owned());
        }
        let message = self
            .mailbox
            .send(
                &self.team,
                &roster,
                &self.role,
                Outgoing {
                    to: To::Roles(heads),
                    kind: Kind::Blocker,
                    body: format!("Blocked on card `{}` ({}): {}", card.id, card.title, args.text),
                    reply_to: None,
                    artifact: None,
                    key: Some(format!("blocked-{}", card.id)),
                },
                now(),
            )
            .map_err(|error| error.to_string())?;
        self.wakes.wake(
            &self.team,
            &crate::teams::wake::receivers(&message, &roster),
            &self.origin,
            "a blocker",
        );
        Ok(format!(
            "The heads of the team are told (message `{}`) and woken. The card stays where it is.",
            message.id
        ))
    }
}
