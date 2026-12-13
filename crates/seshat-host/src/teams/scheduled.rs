//! A scheduled job for a role (29.3c): when the clock says it is due, the role is woken through its team's queue instead of a
//! session of the job's own, so the role's turn has its inbox, its limits, its retries and its place in the rotation.

use seshat_agent_mailbox::{HOST, Kind, Outgoing, To};
use seshat_core_types::Result;

use crate::automation::{Automation, Job, JobRole, NewJob};
use crate::host::Host;
use crate::store::sessions::NewSession;
use crate::teams::Teams;
use crate::teams::mailbox_tools::{now, roster};
use crate::teams::roles::Roles;
use crate::util::invalid;

/// Makes a job that wakes `role` of `team`: the team must work in a project and the role must be in it.
pub(crate) fn make_role_job(
    teams: &dyn Teams,
    roles: &dyn Roles,
    jobs: &Automation,
    team: &str,
    role: &str,
    mut new: NewJob,
) -> Result<Job> {
    let found = teams
        .get(team)?
        .ok_or_else(|| invalid(format!("there is no team `{team}`")))?;
    if found.project.is_none() {
        return Err(invalid(format!("the team `{team}` works in no project")));
    }
    if roles.get(team, role)?.is_none() {
        return Err(invalid(format!("there is no role `{role}` in the team `{team}`")));
    }
    new.role = Some(JobRole {
        team: team.to_owned(),
        role: role.to_owned(),
    });
    jobs.create(new).map_err(invalid)
}

impl Host {
    /// Schedules a job for a role of a team: each run is a message of the host in the role's inbox, with the job's task, and
    /// a wake-up of the role.
    ///
    /// # Errors
    /// The team has no project, the role is not in it, or the job is not valid (see [`Automation::create`](crate::Automation::create)).
    pub fn schedule_role_job(&self, team: &str, role: &str, new: NewJob) -> Result<Job> {
        make_role_job(&*self.teams, &*self.roles, &self.automation, team, role, new)
    }

    /// The conversation a job for a role works under: the one it made at its first run, or a new one in the team's project.
    async fn job_home(&self, job: &Job, project: &str) -> Result<String> {
        if let Some(home) = &job.home {
            let id = seshat_agent_loop::session::SessionId::new(home.clone());
            if self.sessions.meta(&id).await?.is_some() {
                return Ok(home.clone());
            }
        }
        let made = self
            .sessions
            .create(NewSession {
                project: Some(project.to_owned()),
                source: Some("automation".to_owned()),
                title: Some(job.name.clone()),
                parent: None,
                parent_call: None,
            })
            .await?;
        self.automation.set_home(&job.id, made.id.as_str());
        Ok(made.id.as_str().to_owned())
    }

    /// Hands a due job's task to its role: a message of the host, then a wake-up.
    pub(crate) async fn wake_role_for_job(&self, job: &Job) -> std::result::Result<(), String> {
        let target = job.role.as_ref().ok_or("the job has no role")?;
        let found = self
            .teams
            .get(&target.team)
            .map_err(|e| e.message().to_owned())?
            .ok_or_else(|| format!("there is no team `{}`", target.team))?;
        let project = found
            .project
            .ok_or_else(|| format!("the team `{}` works in no project", target.team))?;
        let people = roster(&*self.roles, &target.team)?;
        if !people.contains(&target.role) {
            return Err(format!(
                "there is no role `{}` in the team `{}`",
                target.role, target.team
            ));
        }
        let home = self.job_home(job, &project).await.map_err(|e| e.message().to_owned())?;
        self.mailbox
            .send(
                &target.team,
                &people,
                HOST,
                Outgoing {
                    to: To::Roles(vec![target.role.clone()]),
                    kind: Kind::Message,
                    body: format!("Scheduled job \"{}\": {}", job.name, job.task),
                    reply_to: None,
                    artifact: None,
                    key: None,
                },
                now(),
            )
            .map_err(|e| e.to_string())?;
        self.wakes.wake(
            &target.team,
            std::slice::from_ref(&target.role),
            &home,
            "a scheduled job",
        );
        Ok(())
    }
}
