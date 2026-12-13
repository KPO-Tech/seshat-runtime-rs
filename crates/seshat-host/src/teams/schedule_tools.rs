//! The tools a role uses to schedule work for roles of its team (29.3c): a job that wakes a role through the queue, and the list of
//! the team's jobs.
//!
//! The team comes from the turn, never from the model, so a role schedules only inside its own team. The job is the host's
//! (`Automation`): the person pauses or deletes it with the routes of the jobs.

use std::sync::Arc;

use serde::Deserialize;
use serde_json::{Value, json};
use seshat_agent_tools::{Tool, ToolContext, ToolFuture, ToolOutput};
use seshat_core_types::ToolSpec;

use crate::automation::{Automation, Missed, NewJob, Trigger};
use crate::teams::Teams;
use crate::teams::roles::Roles;
use crate::teams::scheduled::make_role_job;

const SCHEDULE: &str = "role_schedule";
const LIST: &str = "role_jobs";

#[derive(Clone, Copy)]
enum Which {
    Schedule,
    List,
}

struct ScheduleTool {
    spec: ToolSpec,
    which: Which,
    jobs: Automation,
    teams: Arc<dyn Teams>,
    roles: Arc<dyn Roles>,
    team: String,
    role: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ScheduleArgs {
    name: String,
    task: String,
    trigger_type: String,
    #[serde(default)]
    cron: Option<String>,
    #[serde(default)]
    interval: Option<String>,
    #[serde(default)]
    run_at: Option<String>,
    /// The role to wake; the caller when absent.
    #[serde(default)]
    role: Option<String>,
    /// `once` (the default) or `skip`.
    #[serde(default)]
    missed: Option<String>,
}

/// The two tools of a role of `team`.
pub(crate) fn tools(
    jobs: &Automation,
    teams: &Arc<dyn Teams>,
    roles: &Arc<dyn Roles>,
    team: &str,
    role: &str,
) -> Vec<Arc<dyn Tool>> {
    [
        (
            Which::Schedule,
            SCHEDULE,
            "Schedule work for a role of your team (yourself unless you name another): at the time, the role is woken with your \
             `task` as a message of the host, and works in a turn of its own. `trigger_type` is cron (`cron`: five fields, UTC), \
             interval (`interval`: 30m, 24h, 2d) or once (`run_at`: 2026-07-01T09:00:00Z). A run missed while the app was closed \
             is made up once (`missed`: once) or skipped (skip)."
                .to_owned(),
            json!({
                "type": "object",
                "properties": {
                    "name": {"type": "string", "description": "A short name."},
                    "task": {"type": "string", "description": "What the role is to do each time."},
                    "trigger_type": {"type": "string", "enum": ["cron", "interval", "once"]},
                    "cron": {"type": "string"},
                    "interval": {"type": "string"},
                    "run_at": {"type": "string"},
                    "role": {"type": "string", "description": "The role to wake; you by default."},
                    "missed": {"type": "string", "enum": ["once", "skip"]}
                },
                "required": ["name", "task", "trigger_type"],
                "additionalProperties": false
            }),
        ),
        (
            Which::List,
            LIST,
            "List the jobs scheduled for the roles of your team, with who they wake and when they run next.".to_owned(),
            json!({"type": "object", "properties": {}, "required": [], "additionalProperties": false}),
        ),
    ]
    .into_iter()
    .map(|(which, name, description, schema)| {
        Arc::new(ScheduleTool {
            spec: ToolSpec::new(name, description, schema),
            which,
            jobs: jobs.clone(),
            teams: Arc::clone(teams),
            roles: Arc::clone(roles),
            team: team.to_owned(),
            role: role.to_owned(),
        }) as Arc<dyn Tool>
    })
    .collect()
}

impl Tool for ScheduleTool {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    fn read_only(&self) -> bool {
        matches!(self.which, Which::List)
    }

    fn call<'a>(&'a self, input: Value, _ctx: &'a ToolContext) -> ToolFuture<'a> {
        Box::pin(async move {
            let answered = match self.which {
                Which::Schedule => serde_json::from_value(input)
                    .map_err(|error| format!("the arguments are not valid: {error}"))
                    .and_then(|args| self.schedule(args)),
                Which::List => Ok(self.list()),
            };
            match answered {
                Ok(text) => ToolOutput::text(text),
                Err(refused) => ToolOutput::error(refused),
            }
        })
    }
}

impl ScheduleTool {
    fn schedule(&self, args: ScheduleArgs) -> Result<String, String> {
        let trigger = Trigger::parse(
            &args.trigger_type,
            args.cron.as_deref(),
            args.interval.as_deref(),
            args.run_at.as_deref(),
        )?;
        let missed = match args.missed.as_deref() {
            None | Some("once") => Missed::Once,
            Some("skip") => Missed::Skip,
            Some(other) => return Err(format!("`{other}` is not once or skip")),
        };
        let target = args.role.unwrap_or_else(|| self.role.clone());
        let new = NewJob::new(args.name, trigger, args.task).missing(missed);
        let job = make_role_job(&*self.teams, &*self.roles, &self.jobs, &self.team, &target, new)
            .map_err(|error| error.message().to_owned())?;
        Ok(format!(
            "Scheduled `{}` (id {}) for `{target}`: {}.",
            job.name,
            job.id,
            job.trigger.describe()
        ))
    }

    fn list(&self) -> String {
        let lines: Vec<String> = self
            .jobs
            .jobs()
            .into_iter()
            .filter_map(|job| {
                let target = job.role.as_ref().filter(|target| target.team == self.team)?;
                Some(format!(
                    "- {} (id {}) wakes `{}`: {}; status {:?}",
                    job.name,
                    job.id,
                    target.role,
                    job.trigger.describe(),
                    job.status
                ))
            })
            .collect();
        if lines.is_empty() {
            "No job is scheduled for the roles of this team.".to_owned()
        } else {
            lines.join("\n")
        }
    }
}
