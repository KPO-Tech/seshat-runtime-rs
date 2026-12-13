//! A role's session (29.2): each role of a team that works for a conversation has a session of its own, linked to that
//! conversation as a child, with its own history and memory. The same role of the same team finds its session again, after
//! a restart too: the link is kept with the session.

use seshat_agent_loop::session::SessionId;
use seshat_core_types::Result;

use crate::host::Host;
use crate::store::sessions::{ChildSession, NewSession, SessionMeta};
use crate::turn::TurnRequest;
use crate::util::invalid;

/// What marks a child session as a role's: its `source`, and a `parent_call` of `role/<team>/<role>`.
const SOURCE: &str = "role";
const CALL_PREFIX: &str = "role/";

fn call_of(team: &str, role: &str) -> String {
    format!("{CALL_PREFIX}{team}/{role}")
}

/// The team and role a session belongs to, when it is a role's.
fn role_of(meta: &SessionMeta) -> Option<(&str, &str)> {
    // The source counts too: a sub-agent's `parent_call` is an id the model's provider chose.
    if meta.source.as_deref() != Some(SOURCE) {
        return None;
    }
    meta.parent_call.as_deref()?.strip_prefix(CALL_PREFIX)?.split_once('/')
}

/// A role's session, as a listing gives it: the card of the role in the conversation it works for.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct RoleSession {
    /// The team.
    pub team: String,
    /// The role, by its id in the team.
    pub role: String,
    /// Its session, with the title (the role's name), the counts and the dates a card shows.
    pub session: ChildSession,
}

impl Host {
    /// The session of the role `role` of `team`, working for the conversation `parent`: the one it already has there, else a
    /// new one, titled with the role's name and in the conversation's project. A turn started in it with
    /// [`TurnRequest::with_role`](crate::TurnRequest::with_role) carries on from its history.
    ///
    /// # Errors
    /// The conversation does not exist or has no project, the team or the role does not exist or the role cannot run here, or
    /// the team works in another project; or the store fails.
    pub async fn role_session(&self, parent: &SessionId, team: &str, role: &str) -> Result<SessionId> {
        let meta = self
            .sessions
            .meta(parent)
            .await?
            .ok_or_else(|| invalid(format!("there is no conversation `{parent}`")))?;
        let project = meta
            .project
            .ok_or_else(|| invalid("a role works in a project's folder, and this conversation has none"))?;
        let found_team = self
            .teams
            .get(team)?
            .ok_or_else(|| invalid(format!("there is no team `{team}`")))?;
        if found_team.project.as_ref().is_some_and(|linked| *linked != project) {
            return Err(invalid(format!(
                "the team `{team}` works in another project than this conversation's"
            )));
        }
        let found_role = self
            .roles
            .get(team, role)?
            .ok_or_else(|| invalid(format!("there is no role `{role}` in the team `{team}`")))?;
        self.check_role_place(&found_role)?;
        found_role.runnable()?;
        let call = call_of(team, role);
        if let Some(existing) = self
            .sessions
            .children(parent)
            .await?
            .into_iter()
            .find(|child| child.call == call)
        {
            return Ok(existing.id);
        }
        let created = self
            .sessions
            .create(NewSession {
                project: Some(project),
                source: Some(SOURCE.to_owned()),
                title: Some(found_role.name.clone()),
                parent: Some(parent.as_str().to_owned()),
                parent_call: Some(call),
            })
            .await?;
        Ok(created.id)
    }

    /// Makes a turn in a role's session run as that role, whether or not the request names it: what the role may do
    /// follows its session, not the care of the client that sends the message.
    ///
    /// # Errors
    /// The request names another role or brings permission rules of its own, or its session is one under a role's session,
    /// which would run without the role's limits.
    pub(crate) async fn bind_role(&self, request: &mut TurnRequest) -> Result<()> {
        let Some(session) = &request.session else {
            return Ok(());
        };
        let Some(meta) = self.sessions.meta(session).await? else {
            return Ok(());
        };
        let Some((team, role)) = role_of(&meta) else {
            if let Some(parent) = &meta.parent
                && let Some(above) = self.sessions.meta(&SessionId::new(parent.clone())).await?
                && role_of(&above).is_some()
            {
                return Err(invalid(format!(
                    "`{session}` is a session under a role's session: it is not run on its own"
                )));
            }
            return Ok(());
        };
        if request.role.as_ref().is_some_and(|(t, r)| t != team || r != role) {
            return Err(invalid(format!(
                "`{session}` belongs to the role `{role}` of the team `{team}`"
            )));
        }
        if request.policy.is_some() {
            return Err(invalid(
                "a role's turns follow the role's mode: they take no permission rules of their own",
            ));
        }
        request.role = Some((team.to_owned(), role.to_owned()));
        // The session's own project is the one the team is checked against.
        request.project = None;
        Ok(())
    }

    /// The sessions of the roles that work for the conversation `parent`, the first made first.
    ///
    /// # Errors
    /// The store fails.
    pub async fn role_sessions(&self, parent: &SessionId) -> Result<Vec<RoleSession>> {
        Ok(self
            .sessions
            .children(parent)
            .await?
            .into_iter()
            .filter_map(|session| {
                let rest = session.call.strip_prefix(CALL_PREFIX)?;
                let (team, role) = rest.split_once('/')?;
                Some(RoleSession {
                    team: team.to_owned(),
                    role: role.to_owned(),
                    session,
                })
            })
            .collect())
    }
}
