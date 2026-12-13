//! Workflows (ADR 0013, 14.20d): a request taken through planning, building, the checks and a review, each step a
//! turn of the conversation, with the gates kept by the host.
//!
//! A [`Workflow`] is data: steps in order and a bounded loop between building and reviewing. [`Host::start_run`] runs
//! one in a task of its own; the steps go through [`Host::start_turn`] with the step's preset, so the person sees each
//! of them in the conversation. The run waits for the person at the plan ([`Host::continue_run`]); the checks are the
//! host's own (their exit codes, not a model's account); the reviewer's verdict (14.20c) decides the loop. A run is
//! kept in `runs/<run>.json`, and one that stops without ending (stopped by the person, or cut by the process ending)
//! is `interrupted` and never resumed.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use seshat_agent_loop::session::SessionId;
use seshat_model_api::CancellationToken;
use seshat_tools_process::checks::{Check, CheckResult, run_check};
use seshat_tools_process::shell::Shell;
use seshat_tools_work::plan::PlanStatus;
use seshat_tools_work::review::Decision;
use tokio::sync::mpsc;

use crate::host::Host;
use crate::project::checks::ChecksRun;
use crate::project::pull_request::{NewPullRequest, PullRequest, PullRequestState, branch_name, git, title_of};
use crate::project::review::REVIEWER;
use crate::store::sessions::{NewSession, WORKFLOW_SOURCE};
use crate::turn::{TurnEvent, TurnRequest};
use crate::util::{invalid, new_id, now, storage, write_atomic};

/// What a step does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum StepKind {
    /// The agent plans in plan mode (read only) and the run waits for the person's decision.
    Plan,
    /// The agent carries out the approved plan, or the request, or the review's findings.
    Build,
    /// The host runs the project's confirmed checks.
    Checks,
    /// The built-in reviewer judges the change and submits a verdict.
    Review,
    /// The host commits the change with the run's spec and log; the person decides the push, which opens the pull
    /// request (14.20d2).
    PullRequest,
    /// The person merges the pull request, here or on the forge; the host never merges alone (14.20d2).
    Merge,
}

/// What the plan step is told when it first runs (beside the system prompt, 14.20e1).
const PLAN_INSTRUCTION: &str = "This is the plan step of a workflow: read what you need, then submit a plan for the person's request \
     with submit_plan and stop. Do not change anything yet: the person approves the plan first.";

/// What the plan step is told when the person asked for changes to the plan.
const PLAN_CHANGES_INSTRUCTION: &str = "This is the plan step of a workflow, and the person asked for changes to the plan: their message says \
     which. Revise the plan and submit it again with submit_plan (naming the plan's id), then stop.";

/// What the build step is given, as a template: the parts in braces are filled in by the run. The first line is the
/// plan's, or the request's alone when the workflow has no plan; the second comes from the second round on.
const BUILD_TEMPLATE: &str = "Carry out the approved plan (version {version}) for this request: {request}\n\n## The approved plan\n\n{plan}\n\
     (or, without a plan: Make this change: {request})\n\n\
     ## The review asked for changes (round {round} of {rounds})\n\n{findings}\n\nThe earlier build is in the files: make these changes to it.\n\n\
     When it is done, stop: the host runs the project's checks and a reviewer reads the change.";

/// What the reviewer is asked, as a template.
const REVIEW_TEMPLATE: &str = "Review the change made for this request: {request}\n\nCompare it with the plan given in your instructions, then \
     submit your verdict with submit_review.";

/// One step of a workflow.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Step {
    /// What it does.
    pub kind: StepKind,
    /// The preset its turn runs as; `None` is the run's own (the person's choice).
    pub preset: Option<String>,
    /// Whether it may change files.
    pub writes: bool,
    /// What the step is told, or given, as text with `{placeholders}` where the run fills in; empty for the host's own
    /// checks (14.20e3: shown on the Workflows page).
    pub instruction: String,
    /// The preset's own system prompt, when the step has a preset of its own (the reviewer).
    pub prompt: Option<String>,
    /// How far its tools reach: `read_only` (it can read and submit, not change), `agent` (the person's own permission
    /// mode and tools) or `host` (no model: the host does it).
    pub access: &'static str,
    /// The tool that only this step has, by name (`submit_plan`, `submit_review`).
    pub tools: Vec<&'static str>,
    /// What it is given, by name: `request`, `plan`, `findings`, `checks`.
    pub given: Vec<&'static str>,
    /// What ends it: `plan_submitted`, `turn_ended`, `checks_run` or `verdict_submitted`.
    pub ends: &'static str,
}

impl Step {
    fn new(kind: StepKind) -> Self {
        let (instruction, prompt, access, tools, given, ends) = match kind {
            StepKind::Plan => (
                PLAN_INSTRUCTION.to_owned(),
                None,
                "read_only",
                vec!["submit_plan"],
                vec!["request"],
                "plan_submitted",
            ),
            StepKind::Build => (
                BUILD_TEMPLATE.to_owned(),
                None,
                "agent",
                Vec::new(),
                vec!["request", "plan", "findings"],
                "turn_ended",
            ),
            StepKind::Checks => (String::new(), None, "host", Vec::new(), vec!["checks"], "checks_run"),
            StepKind::Review => (
                REVIEW_TEMPLATE.to_owned(),
                Some(crate::project::review::reviewer().system_prompt),
                "read_only",
                vec!["submit_review"],
                vec!["request", "plan", "checks"],
                "verdict_submitted",
            ),
            StepKind::PullRequest => (
                String::new(),
                None,
                "host",
                Vec::new(),
                vec!["request", "plan", "checks", "verdict"],
                "pull_request_opened",
            ),
            StepKind::Merge => (String::new(), None, "host", Vec::new(), vec!["pull_request"], "merged"),
        };
        Self {
            kind,
            preset: (kind == StepKind::Review).then(|| REVIEWER.to_owned()),
            writes: kind == StepKind::Build,
            instruction,
            prompt,
            access,
            tools,
            given,
            ends,
        }
    }
}

/// A line between two steps of a workflow, for a picture of it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Edge {
    /// The index of the step it leaves.
    pub from: usize,
    /// The index of the step it goes to.
    pub to: usize,
    /// `next` (the run goes on) or `changes` (the review asked for changes: back to the build).
    pub kind: &'static str,
    /// What the run waits for on this line: `plan_approval` (the person approves the plan).
    pub gate: Option<&'static str>,
    /// How many times the line may be taken, for a loop.
    pub limit: Option<u32>,
}

/// A named list of steps.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Workflow {
    /// Its id.
    pub id: String,
    /// A name to show.
    pub name: String,
    /// What it is for.
    pub description: String,
    /// The steps, in order.
    pub steps: Vec<Step>,
    /// The most reviews a run makes: after that many asking for changes, it stops.
    pub max_rounds: u32,
    /// A name for its icon: `idea` or `bolt`.
    pub icon: &'static str,
    /// The lines between the steps: the way forward, the person's gates, and the loop back to the build.
    pub edges: Vec<Edge>,
}

/// The lines of a workflow: each step to the next (the plan's goes through the person's approval), and the review back
/// to the build when it asks for changes.
fn edges_of(steps: &[Step], max_rounds: u32) -> Vec<Edge> {
    let mut edges: Vec<Edge> = steps
        .windows(2)
        .enumerate()
        .map(|(from, pair)| Edge {
            from,
            to: from + 1,
            kind: "next",
            gate: match pair[0].kind {
                StepKind::Plan => Some("plan_approval"),
                StepKind::PullRequest => Some("push_approval"),
                _ => None,
            },
            limit: None,
        })
        .collect();
    let review = steps.iter().position(|step| step.kind == StepKind::Review);
    let build = steps.iter().position(|step| step.kind == StepKind::Build);
    if let (Some(from), Some(to)) = (review, build) {
        edges.push(Edge {
            from,
            to,
            kind: "changes",
            gate: None,
            limit: Some(max_rounds),
        });
    }
    edges
}

/// The workflows the app ships (ADR 0013): a feature goes through a plan the person approves; a small change does not.
#[must_use]
pub fn workflows() -> Vec<Workflow> {
    let make = |id: &str, name: &str, description: &str, icon: &'static str, kinds: &[StepKind]| {
        let steps: Vec<Step> = kinds.iter().copied().map(Step::new).collect();
        let max_rounds = 2;
        Workflow {
            id: id.to_owned(),
            name: name.to_owned(),
            description: description.to_owned(),
            edges: edges_of(&steps, max_rounds),
            steps,
            max_rounds,
            icon,
        }
    };
    vec![
        make(
            "idea_to_pr",
            "Idea to pull request",
            "For a feature: a plan you approve, the build on a branch of its own, the project's checks, a review of the \
             change against the plan, then a pull request you decide to push and to merge.",
            "idea",
            &[
                StepKind::Plan,
                StepKind::Build,
                StepKind::Checks,
                StepKind::Review,
                StepKind::PullRequest,
                StepKind::Merge,
            ],
        ),
        make(
            "quick_change",
            "Quick change",
            "For a small change: the build, the project's checks, then a review.",
            "bolt",
            &[StepKind::Build, StepKind::Checks, StepKind::Review],
        ),
    ]
}

/// Where a run stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum RunState {
    /// A step is going on.
    Running,
    /// The plan waits for the person's decision.
    WaitingPlan,
    /// The change is committed on its branch and waits for the person to push it and open the pull request.
    WaitingPush,
    /// The pull request is open and waits for the person to merge it.
    WaitingMerge,
    /// The change was approved and, in a workflow with a pull request, merged.
    Done,
    /// A gate stopped it: the review blocked the change, the rounds or the token budget ran out.
    Stopped,
    /// A step could not go on (no plan, no verdict, a turn that failed).
    Failed,
    /// Stopped by the person, or cut by the process ending; never resumed.
    Interrupted,
}

impl RunState {
    /// Whether the run is over.
    #[must_use]
    pub fn ended(self) -> bool {
        matches!(self, Self::Done | Self::Stopped | Self::Failed | Self::Interrupted)
    }
}

/// How a step went.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum StepState {
    /// Going on, or waiting for the person.
    Running,
    /// Done.
    Done,
    /// Not run, with a note saying why.
    Skipped,
    /// It could not go on.
    Failed,
}

/// A step as it ran (a step run again in a later round is a new record).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct StepRecord {
    /// What it did.
    pub kind: StepKind,
    /// The preset its turn ran as.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
    /// How it went.
    pub state: StepState,
    /// The round it belongs to, from 1.
    pub round: u32,
    /// The tokens its turns used.
    pub tokens: u64,
    /// What to know about it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// When it started and ended, in seconds since the Unix epoch.
    pub started_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[allow(missing_docs)]
    pub ended_at: Option<u64>,
    /// The session its turn ran in, when it had its own (a build, a review: 14.20d1b); the others ran in the run's
    /// conversation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// For a checks step, each check as the host ran it (14.20e2): the step's own, where the session keeps its last.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checks: Option<Vec<CheckResult>>,
    /// For a review step, the verdict it ended on, with the checks the host attached.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<crate::project::review::ReviewRecord>,
}

/// The git side of a run that opens a pull request (14.20d2): where it started, its branch and what became of it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct RunGit {
    /// The branch the host made for the change.
    pub branch: String,
    /// The branch it started from, which the pull request is for.
    pub base_branch: String,
    /// The commit it started from.
    pub base_commit: String,
    /// The commit that holds the change, once the pull request step made it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// The pull request, once the person pushed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pull_request: Option<PullRequest>,
}

/// A run of a workflow, as the host keeps it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct WorkflowRun {
    /// Its id.
    pub id: String,
    /// The conversation its steps run in.
    pub session: String,
    /// The workflow's id.
    pub workflow: String,
    /// What the person asked.
    pub request: String,
    /// Where it stands.
    pub state: RunState,
    /// The index of the current (or last) step in the workflow.
    pub step: usize,
    /// The current round, from 1: one more each time the review asks for changes.
    pub round: u32,
    /// The most rounds.
    pub max_rounds: u32,
    /// The steps as they ran, in order.
    pub steps: Vec<StepRecord>,
    /// The tokens all its turns used.
    pub tokens: u64,
    /// The most tokens it may use, when it has a budget.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_budget: Option<u64>,
    /// The last review's decision.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<Decision>,
    /// Why it ended or waits, in a sentence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// The branch, the commit and the pull request, for a workflow that opens one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git: Option<RunGit>,
    /// When it started and last changed, in seconds since the Unix epoch.
    pub started_at: u64,
    #[allow(missing_docs)]
    pub updated_at: u64,
}

/// What starts a run.
#[derive(Clone)]
#[non_exhaustive]
pub struct RunRequest {
    /// The workflow's id.
    pub workflow: String,
    /// What the person asks.
    pub text: String,
    /// The template of the steps' turns: the model, the mode, and the project or the session (a run needs a project).
    pub turn: TurnRequest,
    /// The most tokens the run may use.
    pub token_budget: Option<u64>,
}

impl RunRequest {
    /// A run of `workflow` for `text`, its turns made from `turn`.
    #[must_use]
    pub fn new(workflow: impl Into<String>, text: impl Into<String>, turn: TurnRequest) -> Self {
        Self {
            workflow: workflow.into(),
            text: text.into(),
            turn,
            token_budget: None,
        }
    }

    /// Stops the run once its turns have used more than `tokens`.
    #[must_use]
    pub fn with_token_budget(mut self, tokens: u64) -> Self {
        self.token_budget = Some(tokens);
        self
    }
}

/// The person's decision on a run waiting at its plan.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RunDecision {
    /// The plan is approved: the run goes on to build it.
    Approve,
    /// The plan needs changes, said in the note: the plan step runs again.
    Changes(String),
    /// The change may be pushed and the pull request opened (the run waits for it after the review approved).
    Push,
    /// The pull request may be merged (the run waits for it once the pull request is open).
    Merge,
}

/// What a run tells while it goes.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum RunEvent {
    /// A step started.
    StepStarted {
        /// Its index in the workflow.
        index: usize,
        /// What it does.
        kind: StepKind,
        /// The round it belongs to.
        round: u32,
        /// The preset its turn runs as.
        preset: Option<String>,
        /// For a step in a session of its own (a build, a review), the key its session is linked by
        /// (`<run>/<index>/<round>`, its `parent_call`): a host shows its turn under it, as a sub-agent's.
        call: Option<String>,
    },
    /// An event of the step's turn.
    Turn {
        /// The step's index.
        index: usize,
        /// The event.
        event: TurnEvent,
    },
    /// A step ended.
    StepEnded {
        /// Its index.
        index: usize,
        /// How it went.
        state: StepState,
        /// What to know about it (the checks' count, the verdict's summary).
        note: Option<String>,
    },
    /// The run stopped for now, or for good: its record says where it stands.
    Paused {
        /// The run as it is.
        run: Box<WorkflowRun>,
    },
}

/// A run started or continued.
#[derive(Debug)]
#[non_exhaustive]
pub struct RunHandle {
    /// The run's id.
    pub run: String,
    /// The conversation its steps run in.
    pub session: SessionId,
    /// Its events, until it waits or ends.
    pub events: mpsc::UnboundedReceiver<RunEvent>,
}

/// The runs going on in this process, each with what stops it.
#[derive(Clone, Default)]
pub(crate) struct ActiveRuns(Arc<Mutex<HashMap<String, CancellationToken>>>);

impl ActiveRuns {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, CancellationToken>> {
        // Each change is one insert or remove: a poisoned lock holds a consistent map.
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Removes the run from the active ones when its task ends, however it ends.
struct Active {
    runs: ActiveRuns,
    id: String,
}

impl Drop for Active {
    fn drop(&mut self) {
        self.runs.lock().remove(&self.id);
    }
}

/// How long a check of a run may take.
const CHECK_TIMEOUT: Duration = Duration::from_mins(10);

impl Host {
    /// The workflows a run can follow.
    #[must_use]
    pub fn workflows(&self) -> Vec<Workflow> {
        workflows()
    }

    /// Removes the runs of a conversation, with it.
    pub(crate) fn forget_runs(&self, session: &SessionId) {
        for run in self.runs(session).unwrap_or_default() {
            let _ = std::fs::remove_file(self.runs_dir().join(format!("{}.json", run.id)));
        }
    }

    fn runs_dir(&self) -> PathBuf {
        self.data_dir.join("runs")
    }

    fn save_run(&self, run: &WorkflowRun) -> seshat_core_types::Result<()> {
        let bytes = serde_json::to_vec_pretty(run).map_err(|e| storage("the run could not be encoded", e))?;
        std::fs::create_dir_all(self.runs_dir())
            .map_err(|e| storage(format!("`{}` could not be created", self.runs_dir().display()), e))?;
        write_atomic(&self.runs_dir().join(format!("{}.json", run.id)), &bytes)
    }

    /// The run `id`; one kept as going on that no task of this process runs was cut, and is marked interrupted.
    ///
    /// # Errors
    /// The id is not a plain id, or the record cannot be read.
    pub fn run(&self, id: &str) -> seshat_core_types::Result<Option<WorkflowRun>> {
        let id = crate::util::safe_component(id)?;
        let path = self.runs_dir().join(format!("{id}.json"));
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(storage(format!("`{}` could not be read", path.display()), e)),
        };
        let mut run: WorkflowRun =
            serde_json::from_str(&text).map_err(|e| storage(format!("`{}` is not a run", path.display()), e))?;
        if run.state == RunState::Running && !self.active_runs.lock().contains_key(&run.id) {
            run.state = RunState::Interrupted;
            run.note = Some("the app stopped while the run was going on".to_owned());
            run.updated_at = now();
            self.save_run(&run)?;
        }
        Ok(Some(run))
    }

    /// The runs of a conversation, the first first.
    ///
    /// # Errors
    /// The records cannot be read.
    pub fn runs(&self, session: &SessionId) -> seshat_core_types::Result<Vec<WorkflowRun>> {
        let entries = match std::fs::read_dir(self.runs_dir()) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(storage("the runs could not be listed", e)),
        };
        let mut runs = Vec::new();
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(id) = name.to_str().and_then(|n| n.strip_suffix(".json")) else {
                continue;
            };
            if let Some(run) = self.run(id)?
                && run.session == session.as_str()
            {
                runs.push(run);
            }
        }
        runs.sort_by(|a, b| (a.started_at, &a.id).cmp(&(b.started_at, &b.id)));
        Ok(runs)
    }

    /// Starts a run of a workflow in a project: its steps run one after the other in a task of their own, until the
    /// run waits for the person or ends.
    ///
    /// # Errors
    /// An unknown workflow, an empty request, no project, or a session that cannot be made.
    pub async fn start_run(self: Arc<Self>, request: RunRequest) -> seshat_core_types::Result<RunHandle> {
        let workflow = workflows()
            .into_iter()
            .find(|w| w.id == request.workflow)
            .ok_or_else(|| invalid(format!("there is no workflow `{}`", request.workflow)))?;
        let text = request.text.trim().to_owned();
        if text.is_empty() {
            return Err(invalid("the request is empty"));
        }
        let session = if let Some(id) = &request.turn.session {
            let meta = self
                .sessions
                .meta(id)
                .await?
                .ok_or_else(|| invalid(format!("there is no session `{id}`")))?;
            if meta.project.is_none() {
                return Err(invalid("a workflow runs in a project: this conversation has none"));
            }
            if self.running_turn(id).is_some() {
                return Err(invalid(format!("a turn is already running in `{id}`")));
            }
            id.clone()
        } else {
            let project = request
                .turn
                .project
                .clone()
                .ok_or_else(|| invalid("a workflow runs in a project: name one"))?;
            if self.projects.get(&project)?.is_none() {
                return Err(invalid(format!("there is no project `{project}`")));
            }
            let new = NewSession {
                project: Some(project),
                title: Some(crate::turn::titles::initial_title(&text).unwrap_or_else(|| workflow.name.clone())),
                ..NewSession::default()
            };
            self.sessions.create(new).await?.id
        };
        // The conversation shows the request: a plan step's turn writes it as its message; without one, the host does.
        if workflow.steps.first().is_none_or(|step| step.kind != StepKind::Plan) {
            self.sessions
                .store()
                .append(&session, &[seshat_core_types::Message::user(text.clone())])
                .await?;
        }
        let started = now();
        let run = WorkflowRun {
            id: new_id("run"),
            session: session.as_str().to_owned(),
            workflow: workflow.id.clone(),
            request: text,
            state: RunState::Running,
            step: 0,
            round: 1,
            max_rounds: workflow.max_rounds,
            steps: Vec::new(),
            tokens: 0,
            token_budget: request.token_budget,
            decision: None,
            note: None,
            git: None,
            started_at: started,
            updated_at: started,
        };
        let mut template = request.turn;
        template.session = Some(session.clone());
        template.project = None;
        Ok(self.drive(run, workflow, template, None))
    }

    /// Goes on with a run that waits for the person: at its plan, approved, it builds, and with changes the plan step
    /// runs again; at its push, the branch is pushed and the pull request opened; at its merge, the pull request is
    /// merged.
    ///
    /// # Errors
    /// No such run, a run that does not wait for this decision, or a template that cannot be made.
    pub fn continue_run(
        self: Arc<Self>,
        id: &str,
        decision: RunDecision,
        turn: TurnRequest,
    ) -> seshat_core_types::Result<RunHandle> {
        let mut run = self
            .run(id)?
            .ok_or_else(|| invalid(format!("there is no run `{id}`")))?;
        let waits_for = match decision {
            RunDecision::Approve | RunDecision::Changes(_) => RunState::WaitingPlan,
            RunDecision::Push => RunState::WaitingPush,
            RunDecision::Merge => RunState::WaitingMerge,
        };
        if run.state != waits_for {
            return Err(invalid(format!("the run `{id}` does not wait for this decision")));
        }
        if self.active_runs.lock().contains_key(id) {
            return Err(invalid(format!("the run `{id}` is going on")));
        }
        let workflow = workflows()
            .into_iter()
            .find(|w| w.id == run.workflow)
            .ok_or_else(|| invalid(format!("there is no workflow `{}`", run.workflow)))?;
        run.state = RunState::Running;
        run.note = None;
        let mut template = turn;
        template.session = Some(SessionId::new(run.session.clone()));
        template.project = None;
        Ok(self.drive(run, workflow, template, Some(decision)))
    }

    /// Looks again at a run waiting for its merge: when the pull request was merged elsewhere, the run is done; when it
    /// was closed, the run stops. Any other run is given as it is. It asks the forge, so it is for a person who opened
    /// the run's page, not for a list.
    ///
    /// # Errors
    /// No such run, or the record cannot be written. A forge that does not answer leaves the run as it is.
    pub async fn refresh_run(&self, id: &str) -> seshat_core_types::Result<WorkflowRun> {
        let mut run = self
            .run(id)?
            .ok_or_else(|| invalid(format!("there is no run `{id}`")))?;
        if run.state != RunState::WaitingMerge || self.active_runs.lock().contains_key(id) {
            return Ok(run);
        }
        let Some(opened) = run.git.as_ref().and_then(|git| git.pull_request.clone()) else {
            return Ok(run);
        };
        let session = SessionId::new(run.session.clone());
        let Some(project) = self
            .sessions
            .meta(&session)
            .await?
            .and_then(|meta| meta.project)
            .and_then(|id| self.projects.get(&id).ok().flatten())
        else {
            return Ok(run);
        };
        let Ok(state) = self.pull_requests.state(&project.path, opened.number).await else {
            return Ok(run);
        };
        let (next, note) = match state {
            PullRequestState::Open => return Ok(run),
            PullRequestState::Merged => (
                RunState::Done,
                format!("pull request #{} was merged on the forge", opened.number),
            ),
            PullRequestState::Closed => (
                RunState::Stopped,
                format!("pull request #{} was closed without being merged", opened.number),
            ),
        };
        run.state = next;
        run.note = Some(note.clone());
        run.updated_at = now();
        if let Some(step) = run.steps.last_mut()
            && step.kind == StepKind::Merge
            && step.state == StepState::Running
        {
            step.state = if next == RunState::Done {
                StepState::Done
            } else {
                StepState::Failed
            };
            step.note = Some(note);
            step.ended_at = Some(now());
        }
        self.save_run(&run)?;
        Ok(run)
    }

    /// Stops a run: its step's turn is interrupted and the run is marked interrupted, for good.
    ///
    /// # Errors
    /// No such run, or the record cannot be written.
    pub fn stop_run(&self, id: &str) -> seshat_core_types::Result<WorkflowRun> {
        let mut run = self
            .run(id)?
            .ok_or_else(|| invalid(format!("there is no run `{id}`")))?;
        let token = self.active_runs.lock().get(id).cloned();
        if let Some(token) = token {
            token.cancel();
            // The step's turn runs in its own session (a build, a review) or in the run's conversation (the plan).
            let running = run
                .steps
                .last()
                .and_then(|step| step.session.clone())
                .unwrap_or_else(|| run.session.clone());
            self.interrupt(&SessionId::new(running));
        }
        if !run.state.ended() {
            run.state = RunState::Interrupted;
            run.note = Some("stopped by the person".to_owned());
            run.updated_at = now();
            if let Some(step) = run.steps.last_mut()
                && step.state == StepState::Running
            {
                step.state = StepState::Failed;
                step.note = Some("stopped by the person".to_owned());
                step.ended_at = Some(now());
            }
            self.save_run(&run)?;
        }
        Ok(run)
    }

    /// Starts the run's task.
    fn drive(
        self: Arc<Self>,
        run: WorkflowRun,
        workflow: Workflow,
        template: TurnRequest,
        decision: Option<RunDecision>,
    ) -> RunHandle {
        let (events, receiver) = mpsc::unbounded_channel();
        let cancel = CancellationToken::new();
        self.active_runs.lock().insert(run.id.clone(), cancel.clone());
        let handle = RunHandle {
            run: run.id.clone(),
            session: SessionId::new(run.session.clone()),
            events: receiver,
        };
        let _ = self.save_run(&run);
        let active = Active {
            runs: self.active_runs.clone(),
            id: run.id.clone(),
        };
        // A run without a plan step changes something no plan of the conversation describes (14.20e1).
        let has_plan = workflow.steps.iter().any(|step| step.kind == StepKind::Plan);
        let records = self.state(&SessionId::new(run.session.clone())).ok();
        if let Some(records) = &records {
            records.set_without_plan(!has_plan);
        }
        tokio::spawn(async move {
            let _active = active;
            let mut driver = Driver {
                host: self,
                run,
                workflow,
                template,
                events,
                cancel,
            };
            driver.go(decision).await;
            if let Some(records) = records {
                records.set_without_plan(false);
            }
        });
        handle
    }
}

/// The first characters of a commit's id.
fn short(commit: &str) -> &str {
    commit.get(..7).unwrap_or(commit)
}

/// A run's task.
struct Driver {
    host: Arc<Host>,
    run: WorkflowRun,
    workflow: Workflow,
    template: TurnRequest,
    events: mpsc::UnboundedSender<RunEvent>,
    cancel: CancellationToken,
}

/// How a step left the run.
enum Next {
    /// To the next step.
    Forward,
    /// Back to the build step, for the review's findings.
    Again,
    /// The run stops here for now or for good, in this state, with this note.
    Pause(RunState, Option<String>),
}

impl Driver {
    fn session(&self) -> SessionId {
        SessionId::new(self.run.session.clone())
    }

    fn save(&mut self) {
        self.run.updated_at = now();
        let _ = self.host.save_run(&self.run);
    }

    async fn go(&mut self, mut decision: Option<RunDecision>) {
        loop {
            if self.cancel.is_cancelled() {
                return self.pause(RunState::Interrupted, Some("stopped by the person".to_owned()));
            }
            let Some(step) = self.workflow.steps.get(self.run.step).cloned() else {
                return self.pause(RunState::Done, None);
            };
            let resumed = decision.take();
            // A decision at a waiting step closes it instead of opening a new one.
            let next = if let (StepKind::Plan, Some(RunDecision::Approve)) = (step.kind, &resumed) {
                self.approve_plan()
            } else if let (StepKind::PullRequest, Some(RunDecision::Push)) = (step.kind, &resumed) {
                self.push().await
            } else if let (StepKind::Merge, Some(RunDecision::Merge)) = (step.kind, &resumed) {
                self.merge().await
            } else {
                // The branch is made before the first write, from a clean tree: a run that cannot have one stops here.
                if step.kind == StepKind::Build
                    && let Err(note) = self.prepare_branch().await
                {
                    return self.pause(RunState::Stopped, Some(note));
                }
                if let Some(RunDecision::Changes(note)) = &resumed {
                    self.close_waiting_plan(note);
                }
                self.open_step(&step);
                let next = match step.kind {
                    StepKind::Plan => self.plan(resumed).await,
                    StepKind::Build => self.build().await,
                    StepKind::Checks => self.checks().await,
                    StepKind::Review => self.review().await,
                    StepKind::PullRequest => self.pull_request().await,
                    StepKind::Merge => self.wait_for_merge(),
                };
                self.close_step(&next);
                next
            };
            if self.cancel.is_cancelled() {
                return self.pause(RunState::Interrupted, Some("stopped by the person".to_owned()));
            }
            if let Some(budget) = self.run.token_budget
                && self.run.tokens > budget
                && !matches!(next, Next::Pause(RunState::Done, _))
            {
                let note = format!("the token budget ({budget}) is spent: {} used", self.run.tokens);
                return self.pause(RunState::Stopped, Some(note));
            }
            match next {
                Next::Forward => self.run.step += 1,
                Next::Again => {
                    self.run.round += 1;
                    self.run.step = self
                        .workflow
                        .steps
                        .iter()
                        .position(|s| s.kind == StepKind::Build)
                        .unwrap_or(0);
                }
                Next::Pause(state, note) => return self.pause(state, note),
            }
            self.save();
        }
    }

    fn pause(&mut self, state: RunState, note: Option<String>) {
        self.run.state = state;
        self.run.note = note;
        if state.ended()
            && let Some(step) = self.run.steps.last_mut()
            && step.state == StepState::Running
        {
            step.state = StepState::Failed;
            step.ended_at = Some(now());
        }
        self.save();
        let _ = self.events.send(RunEvent::Paused {
            run: Box::new(self.run.clone()),
        });
    }

    fn open_step(&mut self, step: &Step) {
        self.run.steps.push(StepRecord {
            kind: step.kind,
            preset: step.preset.clone().or_else(|| self.template.agent.clone()),
            state: StepState::Running,
            round: self.run.round,
            tokens: 0,
            note: None,
            started_at: now(),
            ended_at: None,
            session: None,
            checks: None,
            review: None,
        });
        self.save();
        let own_session = matches!(step.kind, StepKind::Build | StepKind::Review);
        let _ = self.events.send(RunEvent::StepStarted {
            index: self.run.step,
            kind: step.kind,
            round: self.run.round,
            preset: step.preset.clone().or_else(|| self.template.agent.clone()),
            call: own_session.then(|| format!("{}/{}/{}", self.run.id, self.run.step, self.run.round)),
        });
    }

    fn close_step(&mut self, next: &Next) {
        let Some(record) = self.run.steps.last_mut() else {
            return;
        };
        if record.state == StepState::Running {
            record.state = match next {
                Next::Pause(RunState::Failed | RunState::Interrupted, _) => StepState::Failed,
                // A step that waits for the person stays open while they decide.
                Next::Pause(RunState::WaitingPlan | RunState::WaitingPush | RunState::WaitingMerge, _) => return,
                _ => StepState::Done,
            };
        }
        record.ended_at = Some(now());
        let state = record.state;
        let note = record.note.clone();
        let _ = self.events.send(RunEvent::StepEnded {
            index: self.run.step,
            state,
            note,
        });
    }

    /// The person asked for changes: the plan step that waited is done, and says what was asked.
    fn close_waiting_plan(&mut self, note: &str) {
        if let Some(record) = self.run.steps.last_mut()
            && record.kind == StepKind::Plan
            && record.state == StepState::Running
        {
            record.state = StepState::Done;
            record.note = Some(format!("changes asked: {}", note.trim()));
            record.ended_at = Some(now());
        }
        let note = self.run.steps.last().and_then(|record| record.note.clone());
        let _ = self.events.send(RunEvent::StepEnded {
            index: self.run.step,
            state: StepState::Done,
            note,
        });
    }

    /// A session for the current step, kept like a sub-agent's: linked to the run's conversation, in its project, out
    /// of the list. The step's record names it.
    async fn step_session(&mut self) -> seshat_core_types::Result<SessionId> {
        let parent = self.session();
        let project = self.host.sessions.meta(&parent).await?.and_then(|meta| meta.project);
        let (kind, index, round) = match self.run.steps.last() {
            Some(record) => (record.kind, self.run.step, record.round),
            None => (StepKind::Build, self.run.step, self.run.round),
        };
        let title = match kind {
            StepKind::Review => format!("Review, round {round}"),
            _ => format!("Build, round {round}"),
        };
        let new = NewSession {
            project,
            source: Some(WORKFLOW_SOURCE.to_owned()),
            title: Some(title),
            parent: Some(parent.as_str().to_owned()),
            parent_call: Some(format!("{}/{index}/{round}", self.run.id)),
        };
        let id = self.host.sessions.create(new).await?.id;
        if let Some(record) = self.run.steps.last_mut() {
            record.session = Some(id.as_str().to_owned());
        }
        self.save();
        Ok(id)
    }

    /// Notes something about the current step.
    fn note(&mut self, note: impl Into<String>) {
        if let Some(record) = self.run.steps.last_mut() {
            record.note = Some(note.into());
        }
    }

    /// Runs a turn of the step, in the run's conversation or, with `own_session`, in a session of its own linked to it
    /// (14.20d1b); its tokens are counted. `Err` says why it could not go on.
    async fn turn(&mut self, text: String, agent: Option<String>, own_session: bool) -> Result<(), String> {
        self.turn_with(text, None, agent, own_session).await
    }

    /// [`turn`](Self::turn), telling the model `instructions` beside its system prompt rather than as a message.
    async fn turn_with(
        &mut self,
        text: String,
        instructions: Option<String>,
        agent: Option<String>,
        own_session: bool,
    ) -> Result<(), String> {
        let session = if own_session {
            self.step_session().await.map_err(|e| e.message().to_owned())?
        } else {
            self.session()
        };
        let mut request = self.template.clone();
        request.text = text;
        request.instructions = instructions;
        request.session = Some(session);
        request.regenerate = false;
        request.agent = agent.or_else(|| self.template.agent.clone());
        let mut handle = self
            .host
            .start_turn(request)
            .await
            .map_err(|e| e.message().to_owned())?;
        let mut failure = None;
        while let Some(event) = handle.events.recv().await {
            if let TurnEvent::Finished { usage, error, .. } = &event {
                let used = usage.input_tokens + usage.output_tokens;
                self.run.tokens += used;
                if let Some(record) = self.run.steps.last_mut() {
                    record.tokens += used;
                }
                failure.clone_from(error);
            }
            let _ = self.events.send(RunEvent::Turn {
                index: self.run.step,
                event,
            });
        }
        if self.cancel.is_cancelled() {
            return Err("stopped by the person".to_owned());
        }
        match failure {
            Some(error) => Err(format!("the turn failed: {error}")),
            None => Ok(()),
        }
    }

    async fn plan(&mut self, decision: Option<RunDecision>) -> Next {
        let session = self.session();
        // The conversation shows what the person wrote (the request, or what to change); the step's instruction goes
        // beside the system prompt (14.20e1).
        let (text, instructions) = if let Some(RunDecision::Changes(note)) = decision {
            let _ = self.host.request_plan_changes(&session);
            (note.trim().to_owned(), PLAN_CHANGES_INSTRUCTION.to_owned())
        } else {
            if let Err(e) = self.host.set_plan_mode(&session, true) {
                return Next::Pause(RunState::Failed, Some(e.message().to_owned()));
            }
            (self.run.request.clone(), PLAN_INSTRUCTION.to_owned())
        };
        if let Err(problem) = self.turn_with(text, Some(instructions), None, false).await {
            return Next::Pause(RunState::Failed, Some(problem));
        }
        match self.host.plan(&session) {
            Ok(Some(plan)) if plan.status == PlanStatus::Pending => {
                self.note(format!("plan v{} waits for the person", plan.version));
                Next::Pause(
                    RunState::WaitingPlan,
                    Some(format!("the plan (v{}) waits for your decision", plan.version)),
                )
            }
            _ => Next::Pause(RunState::Failed, Some("no plan was submitted".to_owned())),
        }
    }

    /// The person approved the plan: plan mode ends and the plan step is done.
    fn approve_plan(&mut self) -> Next {
        let session = self.session();
        match self.host.approve_plan(&session, true) {
            Ok(Some(plan)) => {
                if let Some(record) = self.run.steps.last_mut()
                    && record.kind == StepKind::Plan
                {
                    record.state = StepState::Done;
                    record.note = Some(format!("plan v{} approved", plan.version));
                    record.ended_at = Some(now());
                }
                let _ = self.events.send(RunEvent::StepEnded {
                    index: self.run.step,
                    state: StepState::Done,
                    note: Some(format!("plan v{} approved", plan.version)),
                });
                Next::Forward
            }
            Ok(None) => Next::Pause(RunState::Failed, Some("there is no plan to approve".to_owned())),
            Err(e) => Next::Pause(RunState::Failed, Some(e.message().to_owned())),
        }
    }

    /// The build, in a session of its own: it is given the request, the approved plan, and in a later round the
    /// review's findings, since it does not see the earlier steps.
    async fn build(&mut self) -> Next {
        let session = self.session();
        let has_plan = self.workflow.steps.iter().any(|step| step.kind == StepKind::Plan);
        let plan = if has_plan {
            self.host.plan(&session).ok().flatten()
        } else {
            None
        };
        let mut text = match plan {
            Some(plan) if plan.status == PlanStatus::Approved => format!(
                "Carry out the approved plan (version {}) for this request: {}\n\n## The approved plan\n\n{}",
                plan.version,
                self.run.request,
                plan.content.trim()
            ),
            _ => format!("Make this change: {}", self.run.request),
        };
        if self.run.round > 1 {
            let _ = write!(
                text,
                "\n\n## The review asked for changes (round {} of {})\n\n{}\n\nThe earlier build is in the files: make \
                 these changes to it.",
                self.run.round,
                self.run.max_rounds,
                self.last_findings()
            );
        }
        text.push_str("\n\nWhen it is done, stop: the host runs the project's checks and a reviewer reads the change.");
        match self.turn(text, None, true).await {
            Ok(()) => Next::Forward,
            Err(problem) => Next::Pause(RunState::Failed, Some(problem)),
        }
    }

    /// The last verdict's findings, a line each.
    fn last_findings(&self) -> String {
        let reviews = self.host.reviews(&self.session()).unwrap_or_default();
        let Some(review) = reviews.last() else {
            return "(the review's findings could not be read)".to_owned();
        };
        let mut text = review.verdict.summary.clone();
        for finding in &review.verdict.findings {
            let place = match finding.line {
                Some(line) => format!("{}:{line}", finding.file),
                None => finding.file.clone(),
            };
            let _ = write!(text, "\n- [{:?}] {place}: {}", finding.severity, finding.message);
        }
        text
    }

    /// The host runs the project's confirmed checks itself, and keeps them as the session's last run.
    async fn checks(&mut self) -> Next {
        let session = self.session();
        let project = match self.host.sessions.meta(&session).await {
            Ok(Some(meta)) => meta.project.and_then(|id| self.host.projects.get(&id).ok().flatten()),
            _ => None,
        };
        let Some(project) = project else {
            return Next::Pause(RunState::Failed, Some("the run's project is gone".to_owned()));
        };
        let checks: Vec<Check> = match project.checks {
            Some(checks) if !checks.is_empty() => checks,
            Some(_) => {
                self.skip("the person chose no checks for this project");
                return Next::Forward;
            }
            None => {
                self.skip("the project's checks are not confirmed: nothing was run");
                return Next::Forward;
            }
        };
        let executor: Arc<dyn seshat_tools_process::process::Executor> = {
            let shells = self.host.shells.lock().unwrap_or_else(PoisonError::into_inner);
            shells
                .executor
                .clone()
                .unwrap_or_else(|| Arc::new(seshat_tools_process::process::HostExecutor))
        };
        let shell = Shell::detect();
        let mut results: Vec<CheckResult> = Vec::with_capacity(checks.len());
        for check in &checks {
            match run_check(
                check,
                &shell,
                executor.as_ref(),
                &project.path,
                CHECK_TIMEOUT,
                &self.cancel,
            )
            .await
            {
                Ok(result) => results.push(result),
                Err(_) => return Next::Pause(RunState::Interrupted, Some("stopped by the person".to_owned())),
            }
        }
        let failed = results.iter().filter(|r| !r.passed).count();
        self.note(if failed == 0 {
            format!("all {} checks passed", results.len())
        } else {
            format!("{failed} of {} checks failed", results.len())
        });
        if let Some(record) = self.run.steps.last_mut() {
            record.checks = Some(results.clone());
        }
        if let Ok(state) = self.host.state(&session) {
            let _ = state.record_checks(ChecksRun { at: now(), results });
        }
        Next::Forward
    }

    /// The project the run works in.
    async fn project(&self) -> Option<crate::store::platform::Project> {
        match self.host.sessions.meta(&self.session()).await {
            Ok(Some(meta)) => meta.project.and_then(|id| self.host.projects.get(&id).ok().flatten()),
            _ => None,
        }
    }

    /// Before the first build of a workflow that opens a pull request: the project is a git repository with a clean
    /// working tree, and the change gets a branch of its own, from the current commit. The reason it cannot is said, and
    /// nothing was written.
    async fn prepare_branch(&mut self) -> Result<(), String> {
        let opens_one = self
            .workflow
            .steps
            .iter()
            .any(|step| step.kind == StepKind::PullRequest);
        if self.run.git.is_some() || !opens_one {
            return Ok(());
        }
        let dir = self
            .project()
            .await
            .map(|project| project.path)
            .ok_or_else(|| "the run's project is gone".to_owned())?;
        if git(&dir, &["rev-parse", "--is-inside-work-tree"]).await.as_deref() != Ok("true") {
            return Err("the project is not a git repository: this workflow opens a pull request. Run `git init` and make a first commit, or use the quick change.".to_owned());
        }
        let base_commit = git(&dir, &["rev-parse", "HEAD"])
            .await
            .map_err(|_| "the repository has no commit yet: make one, then start the run again".to_owned())?;
        let base_branch = git(&dir, &["rev-parse", "--abbrev-ref", "HEAD"]).await?;
        if base_branch == "HEAD" {
            return Err(
                "the repository is on a detached commit: switch to a branch, then start the run again".to_owned(),
            );
        }
        if !git(&dir, &["status", "--porcelain"]).await?.is_empty() {
            return Err(format!(
                "the project has changes that are not committed: commit or stash them, then start the run again (the \
                 run builds on a branch from `{base_branch}`, and a change of yours there would be mixed with it)"
            ));
        }
        let branch = branch_name(&self.run.request, &self.run.id);
        git(&dir, &["switch", "-c", &branch])
            .await
            .map_err(|e| format!("the branch `{branch}` could not be made: {e}"))?;
        self.run.git = Some(RunGit {
            branch,
            base_branch,
            base_commit,
            commit: None,
            pull_request: None,
        });
        self.save();
        Ok(())
    }

    /// The run's spec: the approved plan and its version.
    fn spec(&self) -> String {
        let plan = self.host.plan(&self.session()).ok().flatten();
        match plan {
            Some(plan) => format!(
                "# Spec\n\nRequest: {}\n\nThe plan the person approved (version {}):\n\n{}\n",
                self.run.request.trim(),
                plan.version,
                plan.content.trim()
            ),
            None => format!(
                "# Spec\n\nRequest: {}\n\nThis run had no plan.\n",
                self.run.request.trim()
            ),
        }
    }

    /// The run's log: the steps, the checks as the host ran them, the verdict and its findings, the tokens.
    fn log(&self) -> String {
        let mut text = format!(
            "# Log of run `{}`\n\nRequest: {}\n\n## Steps\n",
            self.run.id,
            self.run.request.trim()
        );
        for step in &self.run.steps {
            let _ = write!(
                text,
                "\n- {:?}, round {}: {:?}, {} tokens",
                step.kind, step.round, step.state, step.tokens
            );
            if let Some(note) = &step.note {
                let _ = write!(text, " ({note})");
            }
        }
        if let Some(checks) = self.run.steps.iter().rev().find_map(|step| step.checks.as_ref()) {
            text.push_str("\n\n## Checks, as the host ran them\n");
            for check in checks {
                let outcome = match (check.passed, check.exit_code, check.timed_out) {
                    (true, _, _) => "passed".to_owned(),
                    (false, _, true) => "timed out".to_owned(),
                    (false, Some(code), _) => format!("failed, exit code {code}"),
                    (false, None, _) => check.error.clone().unwrap_or_else(|| "could not run".to_owned()),
                };
                let _ = write!(
                    text,
                    "\n- `{}` ({}): {outcome}, {} ms",
                    check.name, check.command, check.duration_ms
                );
            }
        }
        if let Some(review) = self.run.steps.iter().rev().find_map(|step| step.review.as_ref()) {
            let _ = write!(
                text,
                "\n\n## Review\n\n{}: {}",
                review.verdict.decision.word(),
                review.verdict.summary
            );
            for finding in &review.verdict.findings {
                let place = match finding.line {
                    Some(line) => format!("{}:{line}", finding.file),
                    None => finding.file.clone(),
                };
                let _ = write!(text, "\n- [{:?}] {place}: {}", finding.severity, finding.message);
            }
            if !review.verdict.judged.is_empty() {
                let _ = write!(text, "\n\nJudged: {}", review.verdict.judged.join("; "));
            }
        }
        let _ = write!(text, "\n\n## Tokens\n\n{} in all.\n", self.run.tokens);
        text
    }

    /// After an approving review: the spec and the log are written under `.seshat/runs/<run>/`, everything is committed
    /// on the branch, and the run waits for the person to push. Pushing is an outward action: it is theirs.
    async fn pull_request(&mut self) -> Next {
        let Some(branch) = self.run.git.clone() else {
            return Next::Pause(RunState::Failed, Some("the run has no branch of its own".to_owned()));
        };
        let Some(project) = self.project().await else {
            return Next::Pause(RunState::Failed, Some("the run's project is gone".to_owned()));
        };
        let dir = project.path;
        let folder = dir.join(".seshat").join("runs").join(&self.run.id);
        let written = std::fs::create_dir_all(&folder)
            .and_then(|()| std::fs::write(folder.join("spec.md"), self.spec()))
            .and_then(|()| std::fs::write(folder.join("log.md"), self.log()));
        if let Err(e) = written {
            return Next::Pause(
                RunState::Failed,
                Some(format!(
                    "the spec and the log could not be written in `{}`: {e}",
                    folder.display()
                )),
            );
        }
        let stopped = |what: &str, e: &str| {
            Next::Pause(
                RunState::Stopped,
                Some(format!(
                    "{what}: {e}. The change is kept on the branch `{}` in your project",
                    branch.branch
                )),
            )
        };
        if let Err(e) = git(&dir, &["add", "-A"]).await {
            return stopped("the change could not be staged", &e);
        }
        let title = title_of(&self.run.request);
        let message = format!(
            "Run {}: built from the request and reviewed; the spec and the log are in .seshat/runs/{}.",
            self.run.id, self.run.id
        );
        if let Err(e) = git(&dir, &["commit", "-m", &title, "-m", &message]).await {
            return stopped("the change could not be committed", &e);
        }
        let commit = match git(&dir, &["rev-parse", "HEAD"]).await {
            Ok(commit) => commit,
            Err(e) => return stopped("the commit could not be read", &e),
        };
        if let Some(git_record) = self.run.git.as_mut() {
            git_record.commit = Some(commit.clone());
        }
        if git(&dir, &["remote", "get-url", "origin"]).await.is_err() {
            return stopped(
                "there is no remote named `origin` to push to",
                &format!(
                    "the change is committed ({}); add a remote and push the branch yourself",
                    short(&commit)
                ),
            );
        }
        let stat = git(
            &dir,
            &["diff", "--shortstat", &format!("{}..{commit}", branch.base_commit)],
        )
        .await
        .unwrap_or_default();
        self.note(format!("committed on `{}` ({})", branch.branch, short(&commit)));
        Next::Pause(
            RunState::WaitingPush,
            Some(format!(
                "`{}` ({}{}) is ready: push it and open the pull request into `{}` when you agree",
                branch.branch,
                short(&commit),
                if stat.is_empty() {
                    String::new()
                } else {
                    format!(", {stat}")
                },
                branch.base_branch
            )),
        )
    }

    /// The person agreed: the branch goes to the remote and the pull request is opened. A failure (no network, `gh` not
    /// signed in) leaves the run waiting, with the reason, so that they can fix it and say push again.
    async fn push(&mut self) -> Next {
        let (Some(branch), Some(project)) = (self.run.git.clone(), self.project().await) else {
            return Next::Pause(RunState::Failed, Some("the run has no branch or no project".to_owned()));
        };
        let dir = project.path;
        let waiting = |why: String| Next::Pause(RunState::WaitingPush, Some(why));
        if let Err(e) = git(&dir, &["push", "-u", "origin", &branch.branch]).await {
            return waiting(format!(
                "the push failed: {e}. The branch `{}` is kept; say push again when it is fixed",
                branch.branch
            ));
        }
        let body = std::fs::read_to_string(dir.join(".seshat").join("runs").join(&self.run.id).join("log.md"))
            .unwrap_or_default();
        let request = NewPullRequest::new(&branch.branch, &branch.base_branch, title_of(&self.run.request), body);
        let opened = match self.host.pull_requests.create(&dir, &request).await {
            Ok(opened) => opened,
            Err(e) => {
                return waiting(format!(
                    "the branch is pushed but the pull request could not be opened: {}. Say push again when it is fixed",
                    e.message()
                ));
            }
        };
        let note = format!("pull request #{}: {}", opened.number, opened.url);
        if let Some(git_record) = self.run.git.as_mut() {
            git_record.pull_request = Some(opened);
        }
        self.finish_waiting_step(&note);
        Next::Forward
    }

    /// The pull request is open: the run waits for the person to merge it, here or on the forge.
    fn wait_for_merge(&mut self) -> Next {
        let Some(opened) = self.run.git.as_ref().and_then(|git| git.pull_request.clone()) else {
            return Next::Pause(RunState::Failed, Some("there is no pull request to merge".to_owned()));
        };
        Next::Pause(
            RunState::WaitingMerge,
            Some(format!(
                "pull request #{} waits for you: merge it here, or on {}",
                opened.number, opened.url
            )),
        )
    }

    /// The person agreed: the pull request is merged. A failure leaves the run waiting, with the reason.
    async fn merge(&mut self) -> Next {
        let (Some(opened), Some(project)) = (
            self.run.git.as_ref().and_then(|g| g.pull_request.clone()),
            self.project().await,
        ) else {
            return Next::Pause(RunState::Failed, Some("there is no pull request to merge".to_owned()));
        };
        if let Err(e) = self.host.pull_requests.merge(&project.path, opened.number).await {
            return Next::Pause(
                RunState::WaitingMerge,
                Some(format!(
                    "pull request #{} could not be merged: {}. Merge it on {}, or say merge again",
                    opened.number,
                    e.message(),
                    opened.url
                )),
            );
        }
        let note = format!("pull request #{} merged", opened.number);
        self.finish_waiting_step(&note);
        Next::Pause(RunState::Done, Some(note))
    }

    /// The step that waited for the person is done, with a note.
    fn finish_waiting_step(&mut self, note: &str) {
        if let Some(record) = self.run.steps.last_mut() {
            record.state = StepState::Done;
            record.note = Some(note.to_owned());
            record.ended_at = Some(now());
        }
        let _ = self.events.send(RunEvent::StepEnded {
            index: self.run.step,
            state: StepState::Done,
            note: Some(note.to_owned()),
        });
    }

    fn skip(&mut self, note: &str) {
        if let Some(record) = self.run.steps.last_mut() {
            record.state = StepState::Skipped;
            record.note = Some(note.to_owned());
        }
    }

    /// The reviewer's turn; its new verdict decides.
    async fn review(&mut self) -> Next {
        let session = self.session();
        let before = self.host.reviews(&session).map_or(0, |r| r.len());
        let text = format!(
            "Review the change made for this request: {}\n\nCompare it with the plan given in your instructions, then \
             submit your verdict with submit_review.",
            self.run.request
        );
        if let Err(problem) = self.turn(text, Some(REVIEWER.to_owned()), true).await {
            return Next::Pause(RunState::Failed, Some(problem));
        }
        let reviews = self.host.reviews(&session).unwrap_or_default();
        let Some(review) = reviews.get(before..).and_then(<[_]>::last) else {
            return Next::Pause(RunState::Failed, Some("the reviewer gave no verdict".to_owned()));
        };
        let decision = review.verdict.decision;
        self.run.decision = Some(decision);
        let kept = review.clone();
        if let Some(record) = self.run.steps.last_mut() {
            record.review = Some(kept);
        }
        self.note(format!("{}: {}", decision.word(), review.verdict.summary));
        match decision {
            Decision::Approve if self.run.step + 1 < self.workflow.steps.len() => Next::Forward,
            Decision::Approve => Next::Pause(RunState::Done, Some("the review approved the change".to_owned())),
            Decision::Block => Next::Pause(RunState::Stopped, Some("the review blocked the change".to_owned())),
            Decision::Changes if self.run.round >= self.run.max_rounds => Next::Pause(
                RunState::Stopped,
                Some(format!(
                    "{} reviews asked for changes: the run stops at its rounds' limit",
                    self.run.round
                )),
            ),
            Decision::Changes => Next::Again,
        }
    }
}
