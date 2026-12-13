//! Workflow runs (14.20d1): the steps as turns of one conversation, the gates kept by the host, with scripted models.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use seshat_agent_loop::session::SessionId;
use seshat_core_types::{Event, Message, StopReason, Usage};
use seshat_host::{
    ForgeFuture, Host, NewPullRequest, PermissionMode, ProjectChange, PullRequest, PullRequestState, PullRequests,
    RunDecision, RunEvent, RunHandle, RunRequest, RunState, StepKind, StepState, TurnRequest, WorkflowRun,
};
use seshat_model_api::{Model, ScriptedModel, Turn};
use seshat_tools_process::checks::Check;

struct Bench {
    host: Arc<Host>,
    project: String,
    dir: std::path::PathBuf,
    _tmp: tempfile::TempDir,
}

/// A host with a project whose one check passes.
fn bench() -> Bench {
    let tmp = tempfile::tempdir().unwrap();
    let host = Host::open(tmp.path().join("data")).unwrap();
    let dir = tmp.path().join("app");
    std::fs::create_dir_all(&dir).unwrap();
    let project = host.projects().add("App", &dir).unwrap();
    let mut change = ProjectChange::default();
    change.checks = Some(vec![Check::new("test", "echo 1 passed")]);
    host.projects().update(&project.id, change).unwrap();
    Bench {
        host: Arc::new(host),
        project: project.id,
        dir,
        _tmp: tmp,
    }
}

/// The forge of a test: it records what the host asks and answers as it is told.
#[derive(Default)]
struct Forge {
    calls: Mutex<Vec<String>>,
    created: Mutex<Option<NewPullRequest>>,
    state: Mutex<Option<PullRequestState>>,
    /// Refuses `create` (as a `gh` that is not signed in does) while it is set.
    refuse_create: Mutex<bool>,
}

impl PullRequests for Forge {
    fn create<'a>(&'a self, _dir: &'a Path, request: &'a NewPullRequest) -> ForgeFuture<'a, PullRequest> {
        Box::pin(async move {
            self.calls.lock().unwrap().push("create".to_owned());
            if *self.refuse_create.lock().unwrap() {
                return Err(seshat_core_types::Error::new(
                    seshat_core_types::ErrorKind::Unavailable,
                    "gh is not signed in",
                ));
            }
            *self.created.lock().unwrap() = Some(request.clone());
            *self.state.lock().unwrap() = Some(PullRequestState::Open);
            Ok(PullRequest::new(7, "https://example.test/o/r/pull/7"))
        })
    }

    fn merge<'a>(&'a self, _dir: &'a Path, number: u64) -> ForgeFuture<'a, ()> {
        Box::pin(async move {
            self.calls.lock().unwrap().push(format!("merge {number}"));
            *self.state.lock().unwrap() = Some(PullRequestState::Merged);
            Ok(())
        })
    }

    fn state<'a>(&'a self, _dir: &'a Path, _number: u64) -> ForgeFuture<'a, PullRequestState> {
        Box::pin(async move { Ok(self.state.lock().unwrap().unwrap_or(PullRequestState::Open)) })
    }
}

/// `git args` in `dir`, which must succeed; what it printed.
fn git(dir: &Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "")
        .env("GIT_CONFIG_SYSTEM", "")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

/// A repository with one commit on `main` and a bare remote called `origin`.
fn init_repo(dir: &Path, remote: &Path) {
    git(dir, &["init", "-q", "-b", "main"]);
    git(dir, &["config", "user.name", "Test"]);
    git(dir, &["config", "user.email", "test@example.test"]);
    git(dir, &["config", "commit.gpgsign", "false"]);
    std::fs::write(dir.join("README.md"), "an app\n").unwrap();
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", "first"]);
    std::fs::create_dir_all(remote).unwrap();
    git(remote, &["init", "-q", "--bare", "-b", "main"]);
    git(dir, &["remote", "add", "origin", &remote.display().to_string()]);
}

/// [`bench`] with a git repository and a bare remote (a workflow that opens a pull request needs them), and a forge that
/// records its calls. Git's own global and system settings are ignored, so a machine's hooks and signing do not matter.
struct GitBench {
    bench: Bench,
    forge: Arc<Forge>,
    remote: std::path::PathBuf,
}

impl std::ops::Deref for GitBench {
    type Target = Bench;
    fn deref(&self) -> &Bench {
        &self.bench
    }
}

fn bench_git() -> GitBench {
    let tmp = tempfile::tempdir().unwrap();
    let forge = Arc::new(Forge::default());
    let host = Host::open(tmp.path().join("data"))
        .unwrap()
        .with_pull_requests(forge.clone());
    let dir = tmp.path().join("app");
    std::fs::create_dir_all(&dir).unwrap();
    let remote = tmp.path().join("remote.git");
    init_repo(&dir, &remote);
    let project = host.projects().add("App", &dir).unwrap();
    let mut change = ProjectChange::default();
    change.checks = Some(vec![Check::new("test", "echo 1 passed")]);
    host.projects().update(&project.id, change).unwrap();
    GitBench {
        bench: Bench {
            host: Arc::new(host),
            project: project.id,
            dir,
            _tmp: tmp,
        },
        forge,
        remote,
    }
}

fn scripted(turns: Vec<Turn>) -> (Arc<ScriptedModel>, TurnRequest) {
    let model = Arc::new(ScriptedModel::new(turns));
    let client: Arc<dyn Model> = model.clone();
    (
        model,
        TurnRequest::new("")
            .with_model(client)
            .with_mode(PermissionMode::Autonomous),
    )
}

/// The run's events until it pauses; the run as it then is.
async fn until_paused(handle: &mut RunHandle) -> (Vec<RunEvent>, WorkflowRun) {
    let mut events = Vec::new();
    while let Some(event) = tokio::time::timeout(Duration::from_secs(30), handle.events.recv())
        .await
        .unwrap()
    {
        if let RunEvent::Paused { run } = &event {
            let run = (**run).clone();
            events.push(event);
            return (events, run);
        }
        events.push(event);
    }
    panic!("the run's events ended without a pause: {events:?}");
}

fn steps(run: &WorkflowRun) -> Vec<(StepKind, StepState, u32)> {
    run.steps.iter().map(|s| (s.kind, s.state, s.round)).collect()
}

fn approve(plan_version: Option<u32>) -> Turn {
    let mut input = json!({"decision": "approve", "summary": "It does what was asked.", "judged": ["the diff"]});
    if let Some(version) = plan_version {
        input["plan_version"] = json!(version);
    }
    Turn::tool_call("v", "submit_review", input)
}

fn changes(plan_version: Option<u32>) -> Turn {
    let mut input = json!({"decision": "changes", "summary": "One thing is missing.", "judged": ["the diff"],
        "findings": [{"severity": "major", "file": "greet.txt", "line": 1, "message": "Say hello, not hi."}]});
    if let Some(version) = plan_version {
        input["plan_version"] = json!(version);
    }
    Turn::tool_call("v", "submit_review", input)
}

fn all_text(model: &ScriptedModel) -> Vec<String> {
    model.requests().iter().map(|r| format!("{:?}", r.messages)).collect()
}

#[tokio::test]
async fn a_quick_change_goes_from_the_request_to_done() {
    let bench = bench();
    let (model, turn) = scripted(vec![
        Turn::tool_call("w", "write_file", json!({"path": "greet.txt", "content": "hello"})),
        Turn::text("Built."),
        approve(None),
        Turn::text("Reviewed."),
    ]);
    let request = RunRequest::new(
        "quick_change",
        "Write greet.txt saying hello.",
        turn.in_project(bench.project.clone()),
    );
    let mut handle = Arc::clone(&bench.host).start_run(request).await.unwrap();
    let (events, run) = until_paused(&mut handle).await;

    assert_eq!(run.state, RunState::Done, "{run:?}");
    assert_eq!(
        steps(&run),
        [
            (StepKind::Build, StepState::Done, 1),
            (StepKind::Checks, StepState::Done, 1),
            (StepKind::Review, StepState::Done, 1)
        ]
    );
    assert_eq!(run.steps[1].note.as_deref(), Some("all 1 checks passed"));
    // Each step keeps what it found (14.20e2): the checks as the host ran them, the verdict with its checks.
    let checks = run.steps[1].checks.as_ref().unwrap();
    assert!(checks.len() == 1 && checks[0].passed && checks[0].command == "echo 1 passed");
    let review = run.steps[2].review.as_ref().unwrap();
    assert_eq!(review.verdict.summary, "It does what was asked.");
    assert!(review.checks.as_ref().unwrap().passed());
    assert_eq!(
        run.decision.map(seshat_tools_work::review::Decision::word),
        Some("approve")
    );
    assert_eq!(std::fs::read_to_string(bench.dir.join("greet.txt")).unwrap(), "hello");
    // The steps' turns were seen as they went, and the review had the host's checks.
    assert!(events.iter().any(|e| matches!(e, RunEvent::Turn { index: 2, .. })));
    let reviews = bench.host.reviews(&handle.session).unwrap();
    assert!(reviews[0].checks.as_ref().unwrap().passed());
    assert_eq!(bench.host.run(&run.id).unwrap().unwrap(), run, "kept as it ended");
    assert_eq!(bench.host.runs(&handle.session).unwrap(), [run]);
    assert_eq!(model.remaining(), 0);
}

#[tokio::test]
async fn an_idea_waits_at_its_plan_is_revised_approved_and_loops_once_on_changes() {
    let bench = bench_git();
    let (model, turn) = scripted(vec![
        // The plan step: a plan, then the run waits.
        Turn::tool_call(
            "p",
            "submit_plan",
            json!({"slug": "greet", "content": "1. Write greet.txt"}),
        ),
        Turn::text("Planned."),
    ]);
    let request = RunRequest::new(
        "idea_to_pr",
        "Greet the visitor.",
        turn.clone().in_project(bench.project.clone()),
    );
    let mut handle = Arc::clone(&bench.host).start_run(request).await.unwrap();
    let session = handle.session.clone();
    let (_, run) = until_paused(&mut handle).await;
    assert_eq!(run.state, RunState::WaitingPlan, "{run:?}");
    assert_eq!(
        steps(&run),
        [(StepKind::Plan, StepState::Running, 1)],
        "the plan step stays open"
    );
    assert!(
        bench.host.is_planning(&session).unwrap(),
        "the plan step ran in plan mode"
    );

    // Changes asked: the plan step runs again with the person's note.
    let plan_id = bench.host.plan(&session).unwrap().unwrap().id;
    let (model2, turn2) = scripted(vec![
        Turn::tool_call(
            "p2",
            "submit_plan",
            json!({"slug": "greet", "plan_id": plan_id, "content": "1. Write greet.txt\n2. Say hello"}),
        ),
        Turn::text("Revised."),
    ]);
    let mut handle = Arc::clone(&bench.host)
        .continue_run(&run.id, RunDecision::Changes("Say hello.".to_owned()), turn2)
        .unwrap();
    let (_, run) = until_paused(&mut handle).await;
    assert_eq!(run.state, RunState::WaitingPlan);
    assert!(
        all_text(&model2)[0].contains("Say hello."),
        "the note reached the model"
    );
    assert_eq!(bench.host.plan(&session).unwrap().unwrap().version, 2);

    // Approved: build, checks, a review asking for changes, build again, checks, an approving review.
    let (model3, turn3) = scripted(vec![
        Turn::tool_call("w", "write_file", json!({"path": "greet.txt", "content": "hi"})),
        Turn::text("Built."),
        changes(Some(2)),
        Turn::text("Reviewed."),
        Turn::tool_call("w2", "write_file", json!({"path": "greet.txt", "content": "hello"})),
        Turn::text("Fixed."),
        approve(Some(2)),
        Turn::text("Reviewed again."),
    ]);
    let mut handle = Arc::clone(&bench.host)
        .continue_run(&run.id, RunDecision::Approve, turn3)
        .unwrap();
    let (_, run) = until_paused(&mut handle).await;
    assert_eq!(run.state, RunState::WaitingPush, "{run:?}");
    assert_eq!(run.round, 2);
    assert_eq!(
        steps(&run),
        [
            (StepKind::Plan, StepState::Done, 1),
            (StepKind::Plan, StepState::Done, 1),
            (StepKind::Build, StepState::Done, 1),
            (StepKind::Checks, StepState::Done, 1),
            (StepKind::Review, StepState::Done, 1),
            (StepKind::Build, StepState::Done, 2),
            (StepKind::Checks, StepState::Done, 2),
            (StepKind::Review, StepState::Done, 2),
            (StepKind::PullRequest, StepState::Running, 2)
        ],
        "the approving review goes on to the pull request, which waits for the push"
    );
    assert_eq!(run.steps[0].note.as_deref(), Some("changes asked: Say hello."));
    assert_eq!(run.steps[1].note.as_deref(), Some("plan v2 approved"));
    assert!(!bench.host.is_planning(&session).unwrap(), "approving left plan mode");
    let texts = all_text(&model3);
    assert!(
        texts[0].contains("Carry out the approved plan (version 2)"),
        "{}",
        texts[0]
    );
    assert!(
        texts[4].contains("round 2 of 2") && texts[4].contains("greet.txt:1: Say hello, not hi."),
        "the build of round 2 is given the findings: {}",
        texts[4]
    );
    assert_eq!(std::fs::read_to_string(bench.dir.join("greet.txt")).unwrap(), "hello");
    assert_eq!(
        bench.host.reviews(&session).unwrap().len(),
        2,
        "both rounds' verdicts are kept"
    );
    let _ = model;
}

#[tokio::test]
async fn the_rounds_limit_and_the_token_budget_stop_a_run() {
    let bench = bench();
    let (_m, turn) = scripted(vec![
        Turn::text("Built."),
        changes(None),
        Turn::text("Reviewed."),
        Turn::text("Built again."),
        changes(None),
        Turn::text("Reviewed again."),
    ]);
    let request = RunRequest::new("quick_change", "Greet.", turn.in_project(bench.project.clone()));
    let mut handle = Arc::clone(&bench.host).start_run(request).await.unwrap();
    let (_, run) = until_paused(&mut handle).await;
    assert_eq!((run.state, run.round), (RunState::Stopped, 2), "{run:?}");
    assert!(run.note.as_deref().unwrap().contains("rounds' limit"), "{:?}", run.note);

    // A build that spends more than the budget: the run stops after it, saying so.
    let usage = Usage {
        input_tokens: 900,
        output_tokens: 300,
        ..Usage::default()
    };
    let costly = Turn::new()
        .event(Event::TextDelta { text: "Built.".into() })
        .event(Event::MessageFinished {
            message: Message::assistant("Built."),
            stop_reason: StopReason::EndTurn,
            usage,
        });
    let (model, turn) = scripted(vec![costly, approve(None), Turn::text("Reviewed.")]);
    let request =
        RunRequest::new("quick_change", "Greet.", turn.in_project(bench.project.clone())).with_token_budget(1000);
    let mut handle = Arc::clone(&bench.host).start_run(request).await.unwrap();
    let (_, run) = until_paused(&mut handle).await;
    assert_eq!(run.state, RunState::Stopped, "{run:?}");
    assert_eq!(run.tokens, 1200);
    assert!(
        run.note.as_deref().unwrap().contains("token budget (1000)"),
        "{:?}",
        run.note
    );
    assert_eq!(steps(&run), [(StepKind::Build, StepState::Done, 1)]);
    assert_eq!(model.remaining(), 2, "nothing ran after the budget");
}

#[tokio::test]
async fn a_stopped_run_and_a_run_cut_by_the_process_stay_interrupted() {
    let bench = bench();
    let slow = Turn::new()
        .delay(Duration::from_mins(1))
        .event(Event::TextDelta { text: "late".into() });
    let (_m, turn) = scripted(vec![slow]);
    let request = RunRequest::new("quick_change", "Greet.", turn.in_project(bench.project.clone()));
    let mut handle = Arc::clone(&bench.host).start_run(request).await.unwrap();
    // Wait for the build's turn to start, then stop the run.
    loop {
        let event = tokio::time::timeout(Duration::from_secs(30), handle.events.recv())
            .await
            .unwrap()
            .unwrap();
        if matches!(event, RunEvent::Turn { .. }) {
            break;
        }
    }
    let stopped = bench.host.stop_run(&handle.run).unwrap();
    assert_eq!(stopped.state, RunState::Interrupted);
    let (_, run) = until_paused(&mut handle).await;
    assert_eq!(run.state, RunState::Interrupted, "{run:?}");
    assert_eq!(steps(&run), [(StepKind::Build, StepState::Failed, 1)]);
    let (_m2, again) = scripted(vec![]);
    assert!(
        Arc::clone(&bench.host)
            .continue_run(&run.id, RunDecision::Approve, again)
            .is_err(),
        "an interrupted run is never resumed"
    );

    // A run kept as going on that no task runs was cut by the process ending.
    let file = bench.host.data_dir().join("runs").join(format!("{}.json", run.id));
    let mut kept: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    kept["state"] = json!("running");
    std::fs::write(&file, kept.to_string()).unwrap();
    let reopened = Host::open(bench.host.data_dir()).unwrap();
    let cut = reopened.run(&run.id).unwrap().unwrap();
    assert_eq!(cut.state, RunState::Interrupted);
    assert!(cut.note.unwrap().contains("app stopped"));
}

#[tokio::test]
async fn a_run_needs_a_project_and_a_known_workflow() {
    let bench = bench();
    let (_m, turn) = scripted(vec![]);
    let nowhere = RunRequest::new("quick_change", "Greet.", turn.clone());
    assert!(
        Arc::clone(&bench.host)
            .start_run(nowhere)
            .await
            .unwrap_err()
            .message()
            .contains("project")
    );
    let unknown = RunRequest::new("deploy", "Greet.", turn.in_project(bench.project.clone()));
    assert!(
        Arc::clone(&bench.host)
            .start_run(unknown)
            .await
            .unwrap_err()
            .message()
            .contains("no workflow")
    );
    let ids: Vec<String> = bench.host.workflows().into_iter().map(|w| w.id).collect();
    assert_eq!(ids, ["idea_to_pr", "quick_change"]);
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // One run told end to end: where each step ran, what each was given, what was kept.
async fn the_build_and_the_review_run_in_sessions_of_their_own_kept_with_the_run() {
    // 14.20d1b: the run's conversation holds the plan; each later step has its own session, linked to it.
    let bench = bench_git();
    let (plan_model, turn) = scripted(vec![
        Turn::tool_call(
            "p",
            "submit_plan",
            json!({"slug": "greet", "content": "1. Say hello in greet.txt"}),
        ),
        Turn::text("Planned."),
    ]);
    let request = RunRequest::new(
        "idea_to_pr",
        "Greet the visitor.",
        turn.in_project(bench.project.clone()),
    );
    let mut handle = Arc::clone(&bench.host).start_run(request).await.unwrap();
    let session = handle.session.clone();
    let (_, run) = until_paused(&mut handle).await;
    let (model, turn) = scripted(vec![
        Turn::tool_call("w", "write_file", json!({"path": "greet.txt", "content": "hello"})),
        Turn::text("Built: the builder's own words."),
        approve(Some(1)),
        Turn::text("Reviewed."),
    ]);
    let mut handle = Arc::clone(&bench.host)
        .continue_run(&run.id, RunDecision::Approve, turn)
        .unwrap();
    let (_, run) = until_paused(&mut handle).await;
    assert_eq!(run.state, RunState::WaitingPush, "{run:?}");

    // Which step ran where.
    let sessions: Vec<(StepKind, bool)> = run.steps.iter().map(|s| (s.kind, s.session.is_some())).collect();
    assert_eq!(
        sessions,
        [
            (StepKind::Plan, false),
            (StepKind::Build, true),
            (StepKind::Checks, false),
            (StepKind::Review, true),
            (StepKind::PullRequest, false)
        ]
    );
    let build = SessionId::new(run.steps[1].session.clone().unwrap());
    let review = SessionId::new(run.steps[3].session.clone().unwrap());
    for child in [&build, &review] {
        let meta = bench.host.sessions().meta(child).await.unwrap().unwrap();
        assert_eq!(meta.parent.as_deref(), Some(session.as_str()));
        assert_eq!(meta.source.as_deref(), Some(seshat_host::WORKFLOW_SOURCE));
        assert_eq!(
            meta.project.as_deref(),
            Some(bench.project.as_str()),
            "in the run's project"
        );
    }
    let listed: Vec<String> = bench
        .host
        .sessions()
        .list(None)
        .await
        .unwrap()
        .iter()
        .map(|s| s.id.as_str().to_owned())
        .collect();
    assert_eq!(
        listed,
        [session.as_str().to_owned()],
        "the step sessions are not conversations of the list"
    );

    // The run's conversation holds the plan's turn only; the host's instructions to the steps are in theirs.
    let main = format!(
        "{:?}",
        bench.host.sessions().get(&session).await.unwrap().unwrap().messages
    );
    assert!(main.contains("Planned.") && !main.contains("builder's own words") && !main.contains("Review the change"));
    // The person's request is the message, as they wrote it; the plan step's instruction went beside the prompt
    // (14.20e1).
    assert!(main.contains("Text { text: \"Greet the visitor.\""), "{main}");
    assert!(!main.contains("This is the plan step"), "{main}");
    let planner = plan_model.requests()[0].clone();
    assert!(
        planner
            .system
            .unwrap_or_default()
            .contains("This is the plan step of a workflow")
    );

    // The build is given the approved plan; the reviewer reads none of the builder's messages.
    let texts = all_text(&model);
    assert!(
        texts[0].contains("## The approved plan") && texts[0].contains("1. Say hello in greet.txt"),
        "{}",
        texts[0]
    );
    let reviewer = model.requests()[2].clone();
    let reviewer_messages = format!("{:?}", reviewer.messages);
    assert!(reviewer_messages.contains("Review the change made"));
    assert!(
        !reviewer_messages.contains("builder's own words"),
        "{reviewer_messages}"
    );
    assert!(
        reviewer
            .system
            .unwrap_or_default()
            .contains("## The plan, version 1 (approved)")
    );

    // The records are the run conversation's.
    let reviews = bench.host.reviews(&session).unwrap();
    assert_eq!(reviews.len(), 1);
    assert!(reviews[0].checks.as_ref().unwrap().passed());
    assert!(bench.host.reviews(&review).unwrap().is_empty());

    // Deleting the conversation takes its step sessions and its runs.
    assert!(bench.host.delete_session(&session).await.unwrap());
    assert!(bench.host.sessions().get(&build).await.unwrap().is_none());
    assert!(bench.host.sessions().get(&review).await.unwrap().is_none());
    assert!(bench.host.run(&run.id).unwrap().is_none(), "the run went with it");
}

#[tokio::test]
async fn a_run_without_a_plan_ignores_the_plan_an_earlier_run_left() {
    // Found in the window (14.20e1): a quick change after an idea, in the same conversation, was built and reviewed
    // against the idea's approved plan.
    let bench = bench_git();
    let (_m, turn) = scripted(vec![
        Turn::tool_call("p", "submit_plan", json!({"slug": "greet", "content": "1. Say hello"})),
        Turn::text("Planned."),
    ]);
    let request = RunRequest::new(
        "idea_to_pr",
        "Greet the visitor.",
        turn.in_project(bench.project.clone()),
    );
    let mut handle = Arc::clone(&bench.host).start_run(request).await.unwrap();
    let session = handle.session.clone();
    let (_, run) = until_paused(&mut handle).await;
    let (_m, turn) = scripted(vec![Turn::text("Built."), approve(Some(1)), Turn::text("Reviewed.")]);
    let mut handle = Arc::clone(&bench.host)
        .continue_run(&run.id, RunDecision::Approve, turn)
        .unwrap();
    assert_eq!(until_paused(&mut handle).await.1.state, RunState::WaitingPush);

    let (model, turn) = scripted(vec![Turn::text("Built."), approve(None), Turn::text("Reviewed.")]);
    let request = RunRequest::new("quick_change", "Add a comment.", turn.in_session(session.clone()));
    let mut handle = Arc::clone(&bench.host).start_run(request).await.unwrap();
    let (_, run) = until_paused(&mut handle).await;
    assert_eq!(
        run.state,
        RunState::Done,
        "a verdict without a plan version is right here: {run:?}"
    );
    let texts = all_text(&model);
    assert!(
        !texts[0].contains("approved plan"),
        "the build is not given the old plan: {}",
        texts[0]
    );
    let reviewer = model.requests()[1].system.clone().unwrap_or_default();
    assert!(reviewer.contains("This change has no plan"), "{reviewer}");
    assert!(!reviewer.contains("1. Say hello"));
    assert!(
        bench.host.plan(&session).unwrap().is_some(),
        "the earlier run's plan is kept"
    );
}

#[test]
fn a_shipped_workflow_describes_its_steps_and_its_lines_for_a_page() {
    // 14.20e3: what the Workflows page draws and shows, from the workflows themselves.
    let all = seshat_host::workflows();
    let idea = all.iter().find(|w| w.id == "idea_to_pr").unwrap();
    assert_eq!(idea.icon, "idea");
    let lines: Vec<String> = idea
        .edges
        .iter()
        .map(|e| format!("{}>{} {} gate={:?} limit={:?}", e.from, e.to, e.kind, e.gate, e.limit))
        .collect();
    assert_eq!(
        lines,
        [
            "0>1 next gate=Some(\"plan_approval\") limit=None".to_owned(),
            "1>2 next gate=None limit=None".to_owned(),
            "2>3 next gate=None limit=None".to_owned(),
            "3>4 next gate=None limit=None".to_owned(),
            "4>5 next gate=Some(\"push_approval\") limit=None".to_owned(),
            format!("3>1 changes gate=None limit=Some({})", idea.max_rounds),
        ],
        "the person's gates sit on the plan's line and the pull request's, and the review loops back to the build"
    );
    let [plan, build, checks, review, pull_request, merge] = idea.steps.as_slice() else {
        panic!("six steps");
    };
    assert_eq!(
        (pull_request.access, pull_request.ends, pull_request.writes),
        ("host", "pull_request_opened", false)
    );
    assert_eq!(
        (merge.access, merge.ends, merge.instruction.as_str()),
        ("host", "merged", "")
    );
    assert_eq!(
        (plan.access, plan.tools.as_slice(), plan.ends),
        ("read_only", ["submit_plan"].as_slice(), "plan_submitted")
    );
    assert!(plan.instruction.contains("submit_plan") && plan.prompt.is_none());
    assert_eq!((build.access, build.writes, build.ends), ("agent", true, "turn_ended"));
    assert_eq!(build.given, ["request", "plan", "findings"]);
    assert!(build.instruction.contains("{plan}") && build.instruction.contains("{findings}"));
    assert_eq!(
        (checks.access, checks.instruction.as_str(), checks.ends),
        ("host", "", "checks_run")
    );
    assert_eq!(
        (review.access, review.tools.as_slice(), review.ends),
        ("read_only", ["submit_review"].as_slice(), "verdict_submitted")
    );
    assert!(
        review
            .prompt
            .as_deref()
            .is_some_and(|prompt| prompt.contains("submit_review")),
        "the reviewer's own prompt"
    );

    let quick = all.iter().find(|w| w.id == "quick_change").unwrap();
    assert_eq!(quick.icon, "bolt");
    assert_eq!(quick.edges.len(), 3);
    assert_eq!(quick.edges[2].kind, "changes");
    assert!(quick.edges.iter().all(|e| e.gate.is_none()), "no plan, no gate");
}

/// A run of `idea_to_pr` to the point where the review approved: the run waits for the push.
async fn idea_until_push(bench: &GitBench) -> (RunHandle, WorkflowRun) {
    let (_m, turn) = scripted(vec![
        Turn::tool_call(
            "p",
            "submit_plan",
            json!({"slug": "greet", "content": "1. Write greet.txt"}),
        ),
        Turn::text("Planned."),
    ]);
    let request = RunRequest::new(
        "idea_to_pr",
        "Greet the visitor, with a \"quote\" and an $x.",
        turn.in_project(bench.project.clone()),
    );
    let mut handle = Arc::clone(&bench.host).start_run(request).await.unwrap();
    let (_, run) = until_paused(&mut handle).await;
    let (_m, turn) = scripted(vec![
        Turn::tool_call("w", "write_file", json!({"path": "greet.txt", "content": "hello"})),
        Turn::text("Built."),
        approve(Some(1)),
        Turn::text("Reviewed."),
    ]);
    let mut handle = Arc::clone(&bench.host)
        .continue_run(&run.id, RunDecision::Approve, turn)
        .unwrap();
    let (_, run) = until_paused(&mut handle).await;
    (handle, run)
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // One run told end to end: the branch, the commit, the wait, the push, the wait, the merge.
async fn an_approved_idea_is_committed_waits_for_the_push_then_for_the_merge_and_both_are_the_persons() {
    let bench = bench_git();
    let (_h, run) = idea_until_push(&bench).await;

    // The change is on a branch of its own, committed with the spec and the log; nothing went out yet.
    assert_eq!(run.state, RunState::WaitingPush, "{run:?}");
    let g = run.git.clone().expect("the run keeps its branch");
    assert!(
        g.branch.starts_with("seshat/greet-the-visitor-with-a-quote-"),
        "{}",
        g.branch
    );
    assert_eq!(g.base_branch, "main");
    assert_eq!(git(&bench.dir, &["rev-parse", "--abbrev-ref", "HEAD"]), g.branch);
    assert_eq!(git(&bench.dir, &["rev-parse", "HEAD"]), g.commit.clone().unwrap());
    assert_ne!(g.commit.as_deref(), Some(g.base_commit.as_str()));
    assert_eq!(
        git(&bench.dir, &["status", "--porcelain"]),
        "",
        "everything is committed"
    );
    let files = git(&bench.dir, &["show", "--name-only", "--format=", "HEAD"]);
    assert!(files.contains("greet.txt"), "{files}");
    assert!(files.contains(&format!(".seshat/runs/{}/spec.md", run.id)), "{files}");
    assert!(files.contains(&format!(".seshat/runs/{}/log.md", run.id)), "{files}");
    let spec = std::fs::read_to_string(bench.dir.join(format!(".seshat/runs/{}/spec.md", run.id))).unwrap();
    assert!(
        spec.contains("1. Write greet.txt") && spec.contains("version 1"),
        "{spec}"
    );
    let log = std::fs::read_to_string(bench.dir.join(format!(".seshat/runs/{}/log.md", run.id))).unwrap();
    assert!(
        log.contains("`test` (echo 1 passed): passed"),
        "the checks as the host ran them: {log}"
    );
    assert!(log.contains("It does what was asked."), "the verdict: {log}");
    assert_eq!(
        git(&bench.dir, &["log", "-1", "--format=%s"]),
        "Greet the visitor, with a \"quote\" and an $x.",
        "the request reached git as an argument, untouched"
    );
    // Pushing is the person's: the remote has no branch, the forge no pull request.
    assert!(
        git(&bench.remote, &["branch", "--list"]).is_empty(),
        "nothing was pushed"
    );
    assert!(bench.forge.calls.lock().unwrap().is_empty());
    assert!(
        run.note
            .as_deref()
            .unwrap()
            .contains("push it and open the pull request"),
        "{:?}",
        run.note
    );

    // The push: the branch goes to the remote and the pull request is opened, then the run waits for the merge.
    let (_m, turn) = scripted(Vec::new());
    let mut handle = Arc::clone(&bench.host)
        .continue_run(&run.id, RunDecision::Push, turn)
        .unwrap();
    let (_, run) = until_paused(&mut handle).await;
    assert_eq!(run.state, RunState::WaitingMerge, "{run:?}");
    assert!(
        git(&bench.remote, &["branch", "--list"]).contains(&g.branch),
        "the branch is on the remote"
    );
    let opened = bench.forge.created.lock().unwrap().clone().unwrap();
    assert_eq!(
        (opened.branch.as_str(), opened.base.as_str()),
        (g.branch.as_str(), "main")
    );
    assert!(opened.title.starts_with("Greet the visitor"), "{}", opened.title);
    assert!(opened.body.contains("Log of run"), "the body is the log");
    assert_eq!(run.git.as_ref().unwrap().pull_request.as_ref().unwrap().number, 7);
    let kinds: Vec<(StepKind, StepState)> = run.steps.iter().map(|s| (s.kind, s.state)).rev().take(2).collect();
    assert_eq!(
        kinds,
        [
            (StepKind::Merge, StepState::Running),
            (StepKind::PullRequest, StepState::Done)
        ]
    );
    assert!(run.steps[run.steps.len() - 2].note.as_deref().unwrap().contains("#7"));
    // A merge is never the host's own: the run only waits, whatever time passes.
    assert!(!bench.forge.calls.lock().unwrap().iter().any(|c| c.starts_with("merge")));

    // A push is not a merge, and a merge before a push is refused.
    let (_m, turn) = scripted(Vec::new());
    assert!(
        Arc::clone(&bench.host)
            .continue_run(&run.id, RunDecision::Push, turn)
            .is_err()
    );

    // The merge.
    let (_m, turn) = scripted(Vec::new());
    let mut handle = Arc::clone(&bench.host)
        .continue_run(&run.id, RunDecision::Merge, turn)
        .unwrap();
    let (_, run) = until_paused(&mut handle).await;
    assert_eq!(run.state, RunState::Done, "{run:?}");
    assert_eq!(bench.forge.calls.lock().unwrap().as_slice(), ["create", "merge 7"]);
    assert_eq!(run.steps.last().unwrap().state, StepState::Done);
}

#[tokio::test]
async fn a_merge_made_on_the_forge_is_seen_when_the_run_is_read_again_and_a_closed_pull_request_stops_it() {
    let bench = bench_git();
    let (_h, run) = idea_until_push(&bench).await;
    let (_m, turn) = scripted(Vec::new());
    let mut handle = Arc::clone(&bench.host)
        .continue_run(&run.id, RunDecision::Push, turn)
        .unwrap();
    let (_, run) = until_paused(&mut handle).await;
    assert_eq!(run.state, RunState::WaitingMerge);

    // Still open on the forge: nothing changes.
    assert_eq!(
        bench.host.refresh_run(&run.id).await.unwrap().state,
        RunState::WaitingMerge
    );
    // The person merged it on the forge.
    *bench.forge.state.lock().unwrap() = Some(PullRequestState::Merged);
    let seen = bench.host.refresh_run(&run.id).await.unwrap();
    assert_eq!(seen.state, RunState::Done, "{seen:?}");
    assert!(seen.note.as_deref().unwrap().contains("merged on the forge"));
    assert_eq!(seen.steps.last().unwrap().state, StepState::Done);
    assert_eq!(bench.host.run(&run.id).unwrap().unwrap().state, RunState::Done, "kept");
    assert!(
        !bench.forge.calls.lock().unwrap().iter().any(|c| c.starts_with("merge")),
        "the host merged nothing"
    );

    // Another run: closed without a merge.
    let (_h, run) = idea_until_push(&bench).await;
    let (_m, turn) = scripted(Vec::new());
    let mut handle = Arc::clone(&bench.host)
        .continue_run(&run.id, RunDecision::Push, turn)
        .unwrap();
    until_paused(&mut handle).await;
    *bench.forge.state.lock().unwrap() = Some(PullRequestState::Closed);
    let seen = bench.host.refresh_run(&run.id).await.unwrap();
    assert_eq!(seen.state, RunState::Stopped);
    assert!(seen.note.as_deref().unwrap().contains("closed without being merged"));
}

#[tokio::test]
async fn a_dirty_tree_or_no_repository_stops_the_run_before_any_write() {
    // A tree with a change of the person's: the run stops, saying what to do, before its build writes anything.
    let bench = bench_git();
    std::fs::write(bench.dir.join("mine.txt"), "my own work").unwrap();
    let (_m, turn) = scripted(vec![
        Turn::tool_call(
            "p",
            "submit_plan",
            json!({"slug": "greet", "content": "1. Write greet.txt"}),
        ),
        Turn::text("Planned."),
    ]);
    let request = RunRequest::new("idea_to_pr", "Greet.", turn.in_project(bench.project.clone()));
    let mut handle = Arc::clone(&bench.host).start_run(request).await.unwrap();
    let (_, run) = until_paused(&mut handle).await;
    let (_m, turn) = scripted(vec![Turn::tool_call(
        "w",
        "write_file",
        json!({"path": "greet.txt", "content": "hello"}),
    )]);
    let mut handle = Arc::clone(&bench.host)
        .continue_run(&run.id, RunDecision::Approve, turn)
        .unwrap();
    let (_, run) = until_paused(&mut handle).await;
    assert_eq!(run.state, RunState::Stopped, "{run:?}");
    assert!(run.note.as_deref().unwrap().contains("not committed"), "{:?}", run.note);
    assert!(
        run.git.is_none() && !bench.dir.join("greet.txt").exists(),
        "nothing was written, no branch was made"
    );
    assert_eq!(git(&bench.dir, &["rev-parse", "--abbrev-ref", "HEAD"]), "main");
    assert!(
        run.steps.iter().all(|s| s.kind != StepKind::Build),
        "the build never started: {:?}",
        steps(&run)
    );

    // Not a repository at all.
    let plain = self::bench();
    let (_m, turn) = scripted(vec![
        Turn::tool_call(
            "p",
            "submit_plan",
            json!({"slug": "greet", "content": "1. Write greet.txt"}),
        ),
        Turn::text("Planned."),
    ]);
    let request = RunRequest::new("idea_to_pr", "Greet.", turn.in_project(plain.project.clone()));
    let mut handle = Arc::clone(&plain.host).start_run(request).await.unwrap();
    let (_, run) = until_paused(&mut handle).await;
    let (_m, turn) = scripted(Vec::new());
    let mut handle = Arc::clone(&plain.host)
        .continue_run(&run.id, RunDecision::Approve, turn)
        .unwrap();
    let (_, run) = until_paused(&mut handle).await;
    assert_eq!(run.state, RunState::Stopped);
    assert!(
        run.note.as_deref().unwrap().contains("not a git repository"),
        "{:?}",
        run.note
    );
}

#[tokio::test]
async fn no_remote_stops_the_run_after_the_commit_with_the_branch_kept_and_a_forge_that_refuses_leaves_it_waiting() {
    // No remote: the change is committed on its branch and the run stops there.
    let bench = bench_git();
    git(&bench.dir, &["remote", "remove", "origin"]);
    let (_h, run) = idea_until_push(&bench).await;
    assert_eq!(run.state, RunState::Stopped, "{run:?}");
    let g = run.git.clone().unwrap();
    assert!(
        run.note.as_deref().unwrap().contains("no remote named `origin`"),
        "{:?}",
        run.note
    );
    assert!(
        run.note.as_deref().unwrap().contains(&g.branch),
        "the branch is named: {:?}",
        run.note
    );
    assert_eq!(
        git(&bench.dir, &["rev-parse", "HEAD"]),
        g.commit.clone().unwrap(),
        "the commit is kept"
    );
    assert!(bench.dir.join("greet.txt").exists());

    // A forge that refuses (no `gh` signed in): the branch is pushed, the run waits with the reason, and says push again.
    let bench = bench_git();
    *bench.forge.refuse_create.lock().unwrap() = true;
    let (_h, run) = idea_until_push(&bench).await;
    let (_m, turn) = scripted(Vec::new());
    let mut handle = Arc::clone(&bench.host)
        .continue_run(&run.id, RunDecision::Push, turn)
        .unwrap();
    let (_, run) = until_paused(&mut handle).await;
    assert_eq!(run.state, RunState::WaitingPush, "{run:?}");
    assert!(
        run.note.as_deref().unwrap().contains("gh is not signed in"),
        "{:?}",
        run.note
    );
    assert!(
        git(&bench.remote, &["branch", "--list"]).contains("seshat/"),
        "the branch is on the remote"
    );
    *bench.forge.refuse_create.lock().unwrap() = false;
    let (_m, turn) = scripted(Vec::new());
    let mut handle = Arc::clone(&bench.host)
        .continue_run(&run.id, RunDecision::Push, turn)
        .unwrap();
    let (_, run) = until_paused(&mut handle).await;
    assert_eq!(run.state, RunState::WaitingMerge, "the second push opened it: {run:?}");
}
