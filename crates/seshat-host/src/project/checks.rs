//! A project's checks, run by the host (14.20b).
//!
//! The person confirms a project's commands (proposed from its files by [`detect`]); the `run_checks` tool runs them in
//! the project's turns, through the turn's shells (the sandbox's when it is on); the host keeps the session's last
//! results beside its task list, so what a review reads is what ran, not what the model said about it.

use std::sync::Arc;

use seshat_agent_loop::session::SessionId;
use seshat_tools_process::checks::{Check, CheckResult, RunChecks, detect};
use seshat_tools_process::process::Executor;
use seshat_tools_process::shell::Shell;

use crate::host::Host;
use crate::store::platform::Project;
use crate::turn::state::SessionState;
use crate::util::{invalid, now};

/// A project's checks: those the person confirmed (`None` until they do) and those its files suggest.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct ProjectChecks {
    /// The confirmed checks; `None` while the person has not confirmed any (an empty list is a choice).
    pub confirmed: Option<Vec<Check>>,
    /// What the project's files suggest, to show before the first run.
    pub found: Vec<Check>,
}

/// A run of a session's checks, as the host saw it.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub struct ChecksRun {
    /// When it ended, in seconds since the Unix epoch.
    pub at: u64,
    /// Each check that ran, in order.
    pub results: Vec<CheckResult>,
}

impl ChecksRun {
    /// Whether every check passed.
    #[must_use]
    pub fn passed(&self) -> bool {
        self.results.iter().all(|r| r.passed)
    }
}

impl Host {
    /// The checks of the project `id`.
    ///
    /// # Errors
    /// There is no such project, or the projects cannot be read.
    pub fn project_checks(&self, id: &str) -> seshat_core_types::Result<ProjectChecks> {
        let project = self
            .projects
            .get(id)?
            .ok_or_else(|| invalid(format!("there is no project `{id}`")))?;
        Ok(ProjectChecks {
            found: detect(&project.path),
            confirmed: project.checks,
        })
    }

    /// The last run of the session's checks, when they ran.
    ///
    /// # Errors
    /// The id is not a plain id.
    pub fn session_checks(&self, session: &SessionId) -> seshat_core_types::Result<Option<ChecksRun>> {
        Ok(self.state(session)?.last_checks())
    }
}

/// The `run_checks` tool of a turn in `project`, run through `executor` (the sandbox's) when there is one; each run is
/// kept in the session's state.
pub(crate) fn checks_tool(
    project: &Project,
    executor: Option<&Arc<dyn Executor>>,
    state: &Arc<SessionState>,
) -> RunChecks {
    let found = if project.checks.is_some() {
        Vec::new()
    } else {
        detect(&project.path)
    };
    let kept = Arc::clone(state);
    let tool = RunChecks::new(project.checks.clone(), found, Shell::detect()).on_run(Arc::new(
        move |results: &[CheckResult]| {
            let _ = kept.record_checks(ChecksRun {
                at: now(),
                results: results.to_vec(),
            });
        },
    ));
    match executor {
        Some(executor) => tool.with_executor(Arc::clone(executor)),
        None => tool,
    }
}
