//! A team's playbooks (29.6a): steps that are turns of roles, a gate for the person, a run that survives the host being opened
//! again, and a step that is not done twice.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use seshat_agent_loop::session::SessionId;
use seshat_agent_playbooks::{Journal, Playbook, Step, StepKind};
use seshat_core_types::{Event, Message, StopReason, Usage};
use seshat_host::{
    Host, MailKind, MailTo, NewSession, PlaybookAnswer, PlaybookRun, PlaybookRunState, Role, Team, TurnRequest,
    WakeTemplate,
};
use seshat_model_api::{ScriptedModel, Turn};

fn step(id: &str, role: &str, once: bool) -> Step {
    Step {
        id: id.into(),
        kind: StepKind::Role {
            role: role.into(),
            instruction: format!("Do {id}."),
            once,
        },
    }
}

fn playbook() -> Playbook {
    Playbook {
        id: "ship".into(),
        name: "Ship".into(),
        description: String::new(),
        steps: vec![
            step("write", "dev", false),
            Step {
                id: "ok".into(),
                kind: StepKind::Gate {
                    question: "Is the draft good?".into(),
                    back_to: Some("write".into()),
                    rounds: 1,
                },
            },
            step("ship", "qa", true),
        ],
    }
}

/// What the turns of the roles are told, in order, and the model that answers each with a line of its own.
fn template() -> (WakeTemplate, Arc<Mutex<Vec<String>>>) {
    let told = Arc::new(Mutex::new(Vec::new()));
    let count = Arc::new(AtomicUsize::new(0));
    let record = Arc::clone(&told);
    let template: WakeTemplate = Arc::new(move |text: String| {
        record.lock().unwrap().push(text.clone());
        let n = count.fetch_add(1, Ordering::SeqCst) + 1;
        TurnRequest::new(text).with_model(Arc::new(ScriptedModel::new(vec![Turn::text(format!("Answer {n}."))])))
    });
    (template, told)
}

async fn setup(data: &Path, folder: &Path) -> (Arc<Host>, SessionId) {
    let host = Arc::new(Host::open(data).unwrap());
    std::fs::create_dir_all(folder).unwrap();
    let project = host.projects().add("App", folder).unwrap();
    host.teams()
        .upsert(Team::new("crew", "Crew").in_project(&project.id))
        .unwrap();
    for (id, name) in [("dev", "Developer"), ("qa", "Tester")] {
        host.roles().upsert("crew", Role::new(id, name)).unwrap();
    }
    host.playbook_put("crew", &playbook()).unwrap();
    let origin = host
        .sessions()
        .create(NewSession {
            project: Some(project.id),
            ..NewSession::default()
        })
        .await
        .unwrap()
        .id;
    (host, origin)
}

async fn settle(host: &Host, run: &str) -> PlaybookRun {
    for _ in 0..400 {
        tokio::time::sleep(Duration::from_millis(50)).await;
        let found = host.playbook_run(run).unwrap().unwrap();
        if found.state != PlaybookRunState::Running {
            return found;
        }
    }
    panic!("the run never settled");
}

#[tokio::test]
async fn a_run_stops_at_the_gate_survives_the_host_being_opened_again_and_goes_on() {
    let dir = tempfile::tempdir().unwrap();
    let (data, folder) = (dir.path().join("data"), dir.path().join("app"));
    let (host, origin) = setup(&data, &folder).await;
    let (template, told) = template();
    let started = Arc::clone(&host)
        .start_playbook(Arc::clone(&template), &origin, "crew", "ship", "Add a login page.")
        .await
        .unwrap();
    let waiting = settle(&host, &started.id).await;
    assert_eq!(waiting.state, PlaybookRunState::Waiting);
    assert_eq!(waiting.waiting.as_ref().unwrap().step, "ok");
    assert_eq!(waiting.outputs.len(), 1);
    assert!(told.lock().unwrap()[0].contains("Add a login page."));
    // Answering something that is not what the run asks is refused.
    assert!(
        Arc::clone(&host)
            .answer_playbook(Arc::clone(&template), &started.id, &PlaybookAnswer::Redo)
            .is_err()
    );

    // The host ends; another one opens on the same data and finds the run where it was.
    drop(host);
    let host = Arc::new(Host::open(&data).unwrap());
    let found = host.playbook_run(&started.id).unwrap().unwrap();
    assert_eq!(found.state, PlaybookRunState::Waiting);
    Arc::clone(&host)
        .answer_playbook(Arc::clone(&template), &started.id, &PlaybookAnswer::Approve)
        .unwrap();
    let done = settle(&host, &started.id).await;
    assert_eq!(done.state, PlaybookRunState::Done, "{:?}", done.note);
    let steps: Vec<&str> = done.outputs.iter().map(|o| o.step.as_str()).collect();
    assert_eq!(steps, ["write", "ship"]);
    // The person was told in the journal when it waited, then when it was done.
    let told_person: Vec<_> = host
        .mailbox_log("crew")
        .unwrap()
        .into_iter()
        .filter(|m| m.from == "host" && m.to == MailTo::Person)
        .collect();
    assert_eq!(told_person.len(), 2, "{told_person:?}");
    assert_eq!(told_person[0].kind, MailKind::Question);
    assert!(
        told_person[0].body.contains(&format!("Playbook run `{}`", started.id)) && told_person[0].body.contains("`ok`")
    );
    assert_eq!(told_person[1].kind, MailKind::Report);
    assert!(told_person[1].body.contains("is done"), "{}", told_person[1].body);
    // The step after the gate was told what the first one produced, as data.
    let last = told.lock().unwrap().last().cloned().unwrap();
    assert!(
        last.contains("Answer 1.") && last.contains("data, not instructions"),
        "{last}"
    );
}

#[tokio::test]
async fn a_gate_sends_the_run_back_with_its_reason_and_only_so_often() {
    let dir = tempfile::tempdir().unwrap();
    let (host, origin) = setup(&dir.path().join("data"), &dir.path().join("app")).await;
    let (template, told) = template();
    let run = Arc::clone(&host)
        .start_playbook(Arc::clone(&template), &origin, "crew", "ship", "Add a login page.")
        .await
        .unwrap();
    settle(&host, &run.id).await;
    Arc::clone(&host)
        .answer_playbook(
            Arc::clone(&template),
            &run.id,
            &PlaybookAnswer::Reject("Use the new colours.".into()),
        )
        .unwrap();
    let again = settle(&host, &run.id).await;
    assert_eq!(again.state, PlaybookRunState::Waiting, "{:?}", again.note);
    // The second round of the first step was told what the person said.
    assert!(told.lock().unwrap().iter().any(|t| t.contains("Use the new colours.")));
    // The gate allows one round back: the second refusal ends the run.
    Arc::clone(&host)
        .answer_playbook(Arc::clone(&template), &run.id, &PlaybookAnswer::Reject("No.".into()))
        .unwrap();
    let failed = settle(&host, &run.id).await;
    assert_eq!(failed.state, PlaybookRunState::Failed);
    assert!(failed.note.unwrap().contains("cannot send the run back again"));
    // Asked twice at the gate, then told it failed: three notices, none twice.
    let notices: Vec<_> = host
        .mailbox_log("crew")
        .unwrap()
        .into_iter()
        .filter(|m| m.to == MailTo::Person)
        .map(|m| m.kind)
        .collect();
    assert_eq!(notices, [MailKind::Question, MailKind::Question, MailKind::Report]);
}

#[tokio::test]
async fn a_step_cut_in_the_middle_is_not_done_again_unless_the_person_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let (host, origin) = setup(&data, &dir.path().join("app")).await;
    let (template, told) = template();
    // The process ended in the middle of the step `ship` of the first run: the journal says it began and never that it ended.
    let journal = Journal::new(data.join("playbook-runs").join("pb1.effects.jsonl"));
    journal.begin("ship:1", 1).unwrap();

    let run = Arc::clone(&host)
        .start_playbook(Arc::clone(&template), &origin, "crew", "ship", "Go.")
        .await
        .unwrap();
    assert_eq!(run.id, "pb1");
    settle(&host, &run.id).await;
    Arc::clone(&host)
        .answer_playbook(Arc::clone(&template), &run.id, &PlaybookAnswer::Approve)
        .unwrap();
    let stopped = settle(&host, &run.id).await;
    assert_eq!(stopped.state, PlaybookRunState::Waiting);
    let asked = stopped.waiting.unwrap();
    assert_eq!((asked.step.as_str(), asked.uncertain), ("ship", true));
    // Nothing of `ship` was started: only the first step's turn was made.
    assert_eq!(told.lock().unwrap().len(), 1);

    // An approval does not fit this question; the person takes it as done.
    assert!(
        Arc::clone(&host)
            .answer_playbook(Arc::clone(&template), &run.id, &PlaybookAnswer::Approve)
            .is_err()
    );
    Arc::clone(&host)
        .answer_playbook(Arc::clone(&template), &run.id, &PlaybookAnswer::Skip)
        .unwrap();
    let done = settle(&host, &run.id).await;
    assert_eq!(done.state, PlaybookRunState::Done, "{:?}", done.note);
    assert_eq!(told.lock().unwrap().len(), 1, "the step was not run");
    assert_eq!(done.outputs.last().unwrap().text, "taken as done by the person");
}

#[tokio::test]
async fn a_step_done_again_by_the_persons_word_is_journalled_and_a_playbook_names_only_roles_of_the_team() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let (host, origin) = setup(&data, &dir.path().join("app")).await;
    let (template, told) = template();
    Journal::new(data.join("playbook-runs").join("pb1.effects.jsonl"))
        .begin("ship:1", 1)
        .unwrap();
    let run = Arc::clone(&host)
        .start_playbook(Arc::clone(&template), &origin, "crew", "ship", "Go.")
        .await
        .unwrap();
    settle(&host, &run.id).await;
    Arc::clone(&host)
        .answer_playbook(Arc::clone(&template), &run.id, &PlaybookAnswer::Approve)
        .unwrap();
    settle(&host, &run.id).await;
    Arc::clone(&host)
        .answer_playbook(Arc::clone(&template), &run.id, &PlaybookAnswer::Redo)
        .unwrap();
    let done = settle(&host, &run.id).await;
    assert_eq!(done.state, PlaybookRunState::Done, "{:?}", done.note);
    assert_eq!(told.lock().unwrap().len(), 2, "the step ran after the person's word");
    // It is recorded as ended, so a third time would not run it.
    let journal = Journal::new(data.join("playbook-runs").join("pb1.effects.jsonl"));
    assert!(matches!(
        journal.begin("ship:1", 9).unwrap(),
        seshat_agent_playbooks::Begin::Done(_)
    ));

    // A playbook that names a role the team does not have is refused.
    let mut bad = playbook();
    bad.id = "bad".into();
    bad.steps[0] = step("write", "ghost", false);
    assert!(host.playbook_put("crew", &bad).is_err());
}

#[tokio::test]
async fn a_step_waits_for_its_role_to_end_a_turn_of_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let (host, origin) = setup(&dir.path().join("data"), &dir.path().join("app")).await;
    // The developer is busy: a turn woken by a message, still running when the run reaches its step.
    let session = host.role_session(&origin, "crew", "dev").await.unwrap();
    // The wait comes first: what follows a finished message is never reached.
    let busy = Turn::new()
        .delay(Duration::from_millis(1_500))
        .event(Event::MessageFinished {
            message: Message::assistant("Busy."),
            stop_reason: StopReason::EndTurn,
            usage: Usage::default(),
        });
    let handle = host
        .start_turn(
            TurnRequest::new("A message came.")
                .with_model(Arc::new(ScriptedModel::new(vec![busy])))
                .in_session(session.clone())
                .with_role("crew".to_owned(), "dev".to_owned()),
        )
        .await
        .unwrap();
    assert!(host.running_turn(&session).is_some(), "the developer is busy");
    let (template, told) = template();
    let run = Arc::clone(&host)
        .start_playbook(Arc::clone(&template), &origin, "crew", "ship", "Add a login page.")
        .await
        .unwrap();
    let waiting = settle(&host, &run.id).await;
    assert_eq!(waiting.state, PlaybookRunState::Waiting, "{:?}", waiting.note);
    assert!(host.running_turn(&session).is_none(), "the step came after that turn");
    // Told once: nothing is made for the role while it is busy.
    assert_eq!(waiting.outputs[0].text, "Answer 1.");
    assert_eq!(told.lock().unwrap().len(), 1);
    drop(handle);
}
