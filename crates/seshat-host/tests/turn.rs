//! A turn end to end on a real folder with scripted models: events, persistence, approvals, questions, interrupt,
//! regenerate, the project folder, attachments and the title.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use seshat_agent_loop::Stop;
use seshat_agent_loop::session::SessionId;
use seshat_agent_tools::{Tool, ToolContext, ToolFuture, ToolOutput, ToolRegistry};
use seshat_core_human::{Answer, Decision, Reply};
use seshat_core_types::{ErrorKind, Event, Message, StopReason, ToolSpec, Usage};
use seshat_host::{Host, NewSession, PermissionMode, Sessions, ToolFactory, TurnEvent, TurnHandle, TurnRequest};
use seshat_model_api::{CancellationToken, EventStream, Model, ModelRequest, ScriptedModel, Turn};

/// A tool that changes something (so it is asked about) and counts its runs.
struct Writer {
    spec: ToolSpec,
    ran: Arc<AtomicUsize>,
}

impl Tool for Writer {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    fn call<'a>(&'a self, _input: Value, _ctx: &'a ToolContext) -> ToolFuture<'a> {
        self.ran.fetch_add(1, Ordering::SeqCst);
        Box::pin(std::future::ready(ToolOutput::text("written")))
    }
}

struct World {
    dir: tempfile::TempDir,
    host: Host,
    ran: Arc<AtomicUsize>,
    dirs: Arc<Mutex<Vec<PathBuf>>>,
}

fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let ran = Arc::new(AtomicUsize::new(0));
    let dirs = Arc::new(Mutex::new(Vec::new()));
    let (counter, seen) = (Arc::clone(&ran), Arc::clone(&dirs));
    let factory: ToolFactory = Arc::new(move |env| {
        seen.lock().unwrap().push(env.dir.to_path_buf());
        let mut tools = ToolRegistry::new();
        tools.register(Arc::new(Writer {
            spec: ToolSpec::new("write_note", "Writes a note.", json!({"type": "object"})),
            ran: Arc::clone(&counter),
        }))?;
        Ok(tools)
    });
    let host = Host::open(dir.path().join("data")).unwrap().with_tools(factory);
    World { dir, host, ran, dirs }
}

fn scripted(turns: Vec<Turn>) -> (Arc<ScriptedModel>, Arc<dyn Model>) {
    let model = Arc::new(ScriptedModel::new(turns));
    let shared: Arc<dyn Model> = Arc::clone(&model) as _;
    (model, shared)
}

async fn next(handle: &mut TurnHandle) -> Option<TurnEvent> {
    tokio::time::timeout(Duration::from_secs(10), handle.events.recv())
        .await
        .expect("the turn went quiet")
}

/// Everything until the channel closes.
async fn drain(handle: &mut TurnHandle) -> Vec<TurnEvent> {
    let mut all = Vec::new();
    while let Some(event) = next(handle).await {
        all.push(event);
    }
    all
}

/// Reads until an event the predicate takes, returning it.
async fn until<T>(handle: &mut TurnHandle, mut pick: impl FnMut(&TurnEvent) -> Option<T>) -> T {
    loop {
        let event = next(handle).await.expect("the turn ended before the event came");
        if let Some(found) = pick(&event) {
            return found;
        }
    }
}

fn finished(events: &[TurnEvent]) -> Stop {
    events
        .iter()
        .find_map(|e| match e {
            TurnEvent::Finished { stop, .. } => Some(*stop),
            _ => None,
        })
        .expect("no Finished event")
}

fn text(events: &[TurnEvent]) -> String {
    events
        .iter()
        .filter_map(|e| match e {
            TurnEvent::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn a_message_is_answered_titled_kept_and_continued() {
    let w = world();
    let (model, client) = scripted(vec![Turn::text("Hi, how can I help?"), Turn::text("Sure.")]);
    let mut handle = w
        .host
        .start_turn(TurnRequest::new("Please plan my trip to Lyon").with_model(client))
        .await
        .unwrap();
    let session = handle.session.clone();
    let events = drain(&mut handle).await;

    assert!(matches!(&events[0], TurnEvent::Started { session: s, .. } if *s == session));
    assert!(
        matches!(&events[1], TurnEvent::Titled { title } if title == "Plan my trip to Lyon"),
        "{:?}",
        events[1]
    );
    assert_eq!(text(&events), "Hi, how can I help?");
    assert_eq!(finished(&events), Stop::Finished);

    let stored = w.host.sessions().get(&session).await.unwrap().unwrap();
    assert_eq!(stored.messages.len(), 2, "the question and the answer are kept");
    let info = &w.host.sessions().list(None).await.unwrap()[0];
    assert_eq!(info.meta.title.as_deref(), Some("Plan my trip to Lyon"));
    assert_eq!(info.message_count, 2);

    let (_model2, client2) = scripted(vec![Turn::text("Sure.")]);
    let mut again = w
        .host
        .start_turn(
            TurnRequest::new("And a hotel?")
                .in_session(session.clone())
                .with_model(client2),
        )
        .await
        .unwrap();
    let events = drain(&mut again).await;
    assert!(
        !events.iter().any(|e| matches!(e, TurnEvent::Titled { .. })),
        "the title stays"
    );
    assert_eq!(
        w.host.sessions().get(&session).await.unwrap().unwrap().messages.len(),
        4
    );

    let request = &model.requests()[0];
    let system = request.system.as_deref().unwrap();
    assert!(
        system.contains("working_directory"),
        "the system prompt is the engine's: {system}"
    );
    assert!(
        request.tools.iter().any(|t| t.name == "ask_user_question"),
        "the host adds the question tool"
    );
    assert!(
        request.tools.iter().any(|t| t.name == "write_note"),
        "and the app's tools are there"
    );
}

#[tokio::test]
async fn nothing_to_say_and_nothing_to_run_on_are_refused_before_anything_starts() {
    let w = world();
    let (_m, client) = scripted(vec![]);
    let empty = w
        .host
        .start_turn(TurnRequest::new("   ").with_model(Arc::clone(&client)))
        .await
        .unwrap_err();
    assert_eq!(empty.kind(), ErrorKind::InvalidInput);
    assert!(
        w.host.sessions().list(None).await.unwrap().len() <= 1,
        "an empty message leaves at most an empty session for the sweep"
    );

    let no_model = w.host.start_turn(TurnRequest::new("hello")).await.unwrap_err();
    assert!(
        no_model.message().contains("no model is chosen"),
        "{}",
        no_model.message()
    );
    let ghost = w
        .host
        .start_turn(
            TurnRequest::new("hi")
                .in_session(SessionId::new("session-404"))
                .with_model(client),
        )
        .await
        .unwrap_err();
    assert!(ghost.message().contains("no session"), "{}", ghost.message());
}

#[tokio::test]
async fn a_change_waits_for_the_person_and_one_turn_runs_per_session() {
    let w = world();
    let (_m, client) = scripted(vec![
        Turn::tool_call("c1", "write_note", json!({})),
        Turn::text("Done."),
        Turn::text("Next."),
    ]);
    let mut handle = w
        .host
        .start_turn(TurnRequest::new("write it").with_model(Arc::clone(&client)))
        .await
        .unwrap();
    let session = handle.session.clone();
    let (request_id, tool) = until(&mut handle, |e| match e {
        TurnEvent::ApprovalRequested { request_id, tool, .. } => Some((request_id.clone(), tool.clone())),
        _ => None,
    })
    .await;
    assert_eq!(tool, "write_note");
    assert_eq!(w.ran.load(Ordering::SeqCst), 0, "not run before the answer");
    assert_eq!(w.host.running_turn(&session).as_deref(), Some(handle.turn_id.as_str()));

    let second = w
        .host
        .start_turn(
            TurnRequest::new("more")
                .in_session(session.clone())
                .with_model(Arc::clone(&client)),
        )
        .await
        .unwrap_err();
    assert!(second.message().contains("already running"), "{}", second.message());

    assert!(w.host.answer(&request_id, Answer::Decision(Decision::Once)));
    assert!(
        !w.host.answer(&request_id, Answer::Decision(Decision::Once)),
        "answered once"
    );
    let events = drain(&mut handle).await;
    assert_eq!(w.ran.load(Ordering::SeqCst), 1);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, TurnEvent::ToolResult { text, is_error: false, .. } if text == "written"))
    );
    assert_eq!(finished(&events), Stop::Finished);

    assert!(
        w.host.running_turn(&session).is_none(),
        "the session is free once the turn is over"
    );
    let mut next_turn = w
        .host
        .start_turn(TurnRequest::new("more").in_session(session).with_model(client))
        .await
        .unwrap();
    assert_eq!(finished(&drain(&mut next_turn).await), Stop::Finished);
}

#[tokio::test]
async fn deleting_a_session_stops_its_running_turn_first() {
    // 14.21c: deleted under a running turn, the session's folder and state went while the agent still worked in them.
    let w = world();
    let (_m, client) = scripted(vec![
        Turn::tool_call("c1", "write_note", json!({})),
        Turn::text("Done."),
    ]);
    let mut handle = w
        .host
        .start_turn(TurnRequest::new("write it").with_model(client))
        .await
        .unwrap();
    let session = handle.session.clone();
    until(&mut handle, |e| match e {
        TurnEvent::ApprovalRequested { request_id, .. } => Some(request_id.clone()),
        _ => None,
    })
    .await;
    assert!(w.host.running_turn(&session).is_some(), "waiting on the person");
    assert!(w.host.delete_session(&session).await.unwrap());
    assert!(
        w.host.running_turn(&session).is_none(),
        "the turn was stopped before the session went"
    );
    let events = drain(&mut handle).await;
    assert!(
        events.iter().any(|e| matches!(e, TurnEvent::Finished { .. })),
        "the turn ended: {events:?}"
    );
}

#[tokio::test]
async fn a_refusal_stops_the_call_and_the_model_is_told() {
    let w = world();
    let (_m, client) = scripted(vec![
        Turn::tool_call("c1", "write_note", json!({})),
        Turn::text("Understood."),
    ]);
    let mut handle = w
        .host
        .start_turn(TurnRequest::new("write it").with_model(client))
        .await
        .unwrap();
    let id = until(&mut handle, |e| match e {
        TurnEvent::ApprovalRequested { request_id, .. } => Some(request_id.clone()),
        _ => None,
    })
    .await;
    w.host.answer(&id, Answer::Decision(Decision::deny("not now")));
    let events = drain(&mut handle).await;
    assert_eq!(w.ran.load(Ordering::SeqCst), 0);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, TurnEvent::ToolResult { is_error: true, text, .. } if text.contains("not now"))),
        "{events:?}"
    );
    assert_eq!(finished(&events), Stop::Finished);
}

#[tokio::test]
async fn the_mode_decides_what_is_asked() {
    let w = world();
    for (mode, asks, runs, denied) in [
        (PermissionMode::Autonomous, false, 1, false),
        (PermissionMode::ReadOnly, false, 0, true),
    ] {
        let before = w.ran.load(Ordering::SeqCst);
        let (_m, client) = scripted(vec![Turn::tool_call("c1", "write_note", json!({})), Turn::text("ok")]);
        let mut handle = w
            .host
            .start_turn(TurnRequest::new("write it").with_mode(mode).with_model(client))
            .await
            .unwrap();
        let events = drain(&mut handle).await;
        assert_eq!(
            events.iter().any(|e| matches!(e, TurnEvent::ApprovalRequested { .. })),
            asks,
            "{mode:?}"
        );
        assert_eq!(w.ran.load(Ordering::SeqCst) - before, runs, "{mode:?}");
        assert_eq!(
            events.iter().any(|e| matches!(e, TurnEvent::Denied { .. })),
            denied,
            "{mode:?}"
        );
    }
}

#[tokio::test]
async fn the_model_can_ask_a_question_and_gets_the_answer() {
    let w = world();
    let question = json!({"questions": [{
        "question": "Which city?", "header": "City",
        "options": [{"label": "Lyon", "description": "France"}, {"label": "Turin", "description": "Italy"}]
    }]});
    let (_m, client) = scripted(vec![
        Turn::tool_call("c1", "ask_user_question", question),
        Turn::text("Lyon it is."),
    ]);
    let mut handle = w
        .host
        .start_turn(TurnRequest::new("plan a trip").with_model(client))
        .await
        .unwrap();
    let (id, asked) = until(&mut handle, |e| match e {
        TurnEvent::QuestionAsked { request_id, questions } => Some((request_id.clone(), questions.clone())),
        _ => None,
    })
    .await;
    assert_eq!(asked[0].question, "Which city?");
    w.host.answer(&id, Answer::Replies(vec![Reply::selected(["Lyon"])]));
    let events = drain(&mut handle).await;
    assert!(
        events
            .iter()
            .any(|e| matches!(e, TurnEvent::ToolResult { text, .. } if text.contains("Lyon"))),
        "{events:?}"
    );
    assert_eq!(text(&events), "Lyon it is.");
}

#[tokio::test]
async fn an_interrupt_ends_the_turn_releases_what_it_waited_on_and_frees_the_session() {
    let w = world();
    let (_m, client) = scripted(vec![Turn::tool_call("c1", "write_note", json!({}))]);
    let mut handle = w
        .host
        .start_turn(TurnRequest::new("write it").with_model(client))
        .await
        .unwrap();
    let session = handle.session.clone();
    let id = until(&mut handle, |e| match e {
        TurnEvent::ApprovalRequested { request_id, .. } => Some(request_id.clone()),
        _ => None,
    })
    .await;
    assert!(w.host.interrupt(&session));
    let events = drain(&mut handle).await;
    assert_eq!(finished(&events), Stop::Cancelled);
    assert_eq!(w.ran.load(Ordering::SeqCst), 0);
    assert!(
        !w.host.answer(&id, Answer::Decision(Decision::Once)),
        "nothing waits any more"
    );
    assert!(!w.host.interrupt(&session), "no turn is running");
    assert!(w.host.running_turn(&session).is_none());
}

#[tokio::test]
async fn regenerating_asks_the_last_question_again_in_place_of_the_last_answer() {
    let w = world();
    let (_m, first) = scripted(vec![Turn::text("First answer.")]);
    let mut handle = w
        .host
        .start_turn(TurnRequest::new("What is Rust?").with_model(first))
        .await
        .unwrap();
    let session = handle.session.clone();
    drain(&mut handle).await;

    let (model, second) = scripted(vec![Turn::text("Second answer.")]);
    let mut again = w
        .host
        .start_turn(TurnRequest::regenerate(session.clone()).with_model(second))
        .await
        .unwrap();
    let events = drain(&mut again).await;
    assert_eq!(text(&events), "Second answer.");
    let stored = w.host.sessions().get(&session).await.unwrap().unwrap();
    assert_eq!(stored.messages.len(), 2, "still one question and one answer");
    assert_eq!(stored.messages[0].text(), "What is Rust?");
    assert_eq!(stored.messages[1].text(), "Second answer.");
    assert_eq!(
        model.requests()[0].messages[0].text(),
        "What is Rust?",
        "the model saw the question once"
    );

    let empty = w.host.sessions().create(NewSession::default()).await.unwrap();
    let (_m, third) = scripted(vec![]);
    let error = w
        .host
        .start_turn(TurnRequest::regenerate(empty.id).with_model(third))
        .await
        .unwrap_err();
    assert!(error.message().contains("no question"), "{}", error.message());
}

/// Writes a summary, and renames the conversation before it answers, as the person may while it is written.
struct RenamedMeanwhile {
    sessions: Sessions,
    id: SessionId,
}

impl Model for RenamedMeanwhile {
    fn stream(&self, _request: &ModelRequest, _cancel: CancellationToken) -> EventStream {
        let (sessions, id) = (self.sessions.clone(), self.id.clone());
        Box::pin(futures_util::stream::once(async move {
            sessions.rename(&id, "Renamed meanwhile").await.unwrap();
            Ok(Event::MessageFinished {
                message: Message::assistant("The summary."),
                stop_reason: StopReason::EndTurn,
                usage: Usage::default(),
            })
        }))
    }
}

#[tokio::test]
async fn a_rename_made_while_a_compaction_writes_its_summary_is_kept() {
    let w = world();
    let sessions = w.host.sessions();
    let id = sessions.create(NewSession::default()).await.unwrap().id;
    let messages: Vec<Message> = (0..30)
        .map(|i| {
            let text = format!("{i} {}", "words of an earlier part of the study ".repeat(40));
            if i % 2 == 0 {
                Message::user(text)
            } else {
                Message::assistant(text)
            }
        })
        .collect();
    sessions.store().append(&id, &messages).await.unwrap();
    let model: Arc<dyn Model> = Arc::new(RenamedMeanwhile {
        sessions: sessions.clone(),
        id: id.clone(),
    });

    w.host.compact_with(&id, &model, 200_000).await.unwrap();

    let stored = sessions.get(&id).await.unwrap().unwrap();
    assert!(!stored.archived.is_empty(), "it was compacted");
    assert_eq!(
        sessions.meta(&id).await.unwrap().unwrap().title.as_deref(),
        Some("Renamed meanwhile")
    );
}

#[tokio::test]
async fn a_turn_works_in_the_project_folder_or_else_in_the_session_folder() {
    let w = world();
    let project_dir = w.dir.path().join("app");
    std::fs::create_dir(&project_dir).unwrap();
    let project = w.host.projects().add("App", &project_dir).unwrap();

    let (_m, client) = scripted(vec![Turn::text("ok")]);
    let mut handle = w
        .host
        .start_turn(
            TurnRequest::new("hello")
                .in_project(project.id.clone())
                .with_model(client),
        )
        .await
        .unwrap();
    drain(&mut handle).await;
    let (_m, client) = scripted(vec![Turn::text("ok")]);
    let mut loose = w
        .host
        .start_turn(TurnRequest::new("hello").with_model(client))
        .await
        .unwrap();
    drain(&mut loose).await;

    let dirs = w.dirs.lock().unwrap().clone();
    assert_eq!(dirs[0], project.path, "the project's folder");
    assert!(
        dirs[1].starts_with(w.host.data_dir().join("workspaces")),
        "{}",
        dirs[1].display()
    );
    assert!(dirs[1].is_dir());
}

#[tokio::test]
async fn attached_files_are_listed_by_path_in_the_system_prompt() {
    let w = world();
    let session = w.host.sessions().create(NewSession::default()).await.unwrap();
    let file = w.host.files().add(&session.id, "report.pdf", b"%PDF-1").unwrap();
    let path = w.host.files().content_path(&file.id).unwrap().unwrap();
    let (model, client) = scripted(vec![Turn::text("ok")]);
    let mut handle = w
        .host
        .start_turn(
            TurnRequest::new("summarize the report")
                .in_session(session.id)
                .with_model(client),
        )
        .await
        .unwrap();
    drain(&mut handle).await;
    let system = model.requests()[0].system.clone().unwrap();
    assert!(system.contains("Files attached to this conversation"), "{system}");
    assert!(
        system.contains(&path.display().to_string()),
        "the path, not the bytes: {system}"
    );
    assert!(!system.contains("%PDF-1"));
}

#[tokio::test]
async fn what_the_browser_server_wrote_is_read_without_asking() {
    let dir = tempfile::tempdir().unwrap();
    let host = Host::open(dir.path().join("data")).unwrap();
    let files = host.data_dir().join("browser").join("files");
    std::fs::create_dir_all(&files).unwrap();
    let page = files.join("page.yml");
    std::fs::write(&page, "- heading \"Example Domain\"").unwrap();
    // Beside it, what the browser keeps for itself stays as far as any file outside the working folder.
    let kept = host.data_dir().join("browser").join("profile.txt");
    std::fs::write(&kept, "signed in").unwrap();

    let (model, client) = scripted(vec![
        Turn::tool_call("c1", "read_file", json!({"path": page})),
        Turn::tool_call("c2", "read_file", json!({"path": kept})),
        Turn::text("ok"),
    ]);
    let request = TurnRequest::new("what is on the page").with_model(client);
    let mut handle = host.start_turn(request).await.unwrap();
    // The first read asked nothing: the one card of the turn is for the second.
    let (id, asked) = until(&mut handle, |e| match e {
        TurnEvent::QuestionAsked { request_id, questions } => Some((request_id.clone(), questions.clone())),
        _ => None,
    })
    .await;
    assert!(format!("{asked:?}").contains("profile.txt"), "{asked:?}");
    host.answer(&id, Answer::Replies(vec![Reply::selected(Vec::<String>::new())]));
    let events = drain(&mut handle).await;
    assert_eq!(finished(&events), Stop::Finished);
    let said = |at: usize| format!("{:?}", model.requests()[at].messages.last().unwrap());
    assert!(said(1).contains("Example Domain"), "{}", said(1));
    assert!(!said(2).contains("signed in"), "{}", said(2));
}

#[tokio::test]
async fn a_request_for_access_is_asked_once_by_its_own_card() {
    let dir = tempfile::tempdir().unwrap();
    let outside = dir.path().join("elsewhere");
    std::fs::create_dir(&outside).unwrap();
    let host = Host::open(dir.path().join("data")).unwrap();
    let asking = || json!({"paths": [outside], "access": "write", "reason": "to put the report there"});
    for mode in [PermissionMode::Ask, PermissionMode::Smart] {
        let (_m, client) = scripted(vec![
            Turn::tool_call("c1", "request_permissions", asking()),
            Turn::text("ok"),
        ]);
        let request = TurnRequest::new("save it elsewhere").with_mode(mode).with_model(client);
        let mut handle = host.start_turn(request).await.unwrap();
        // The first thing asked is the access itself.
        let (id, card) = until(&mut handle, |e| match e {
            TurnEvent::ApprovalRequested { tool, .. } => panic!("{mode:?}: {tool} was asked about first"),
            TurnEvent::QuestionAsked { request_id, questions } => Some((request_id.clone(), questions.clone())),
            _ => None,
        })
        .await;
        let said = format!("{card:?}");
        assert!(
            said.contains("elsewhere") && said.contains("(read and change)") && said.contains("report"),
            "{said}"
        );
        host.answer(&id, Answer::Replies(vec![Reply::selected(Vec::<String>::new())]));
        assert_eq!(finished(&drain(&mut handle).await), Stop::Finished);
    }
    // Reading only, it is refused, and nothing is asked.
    let (model, client) = scripted(vec![
        Turn::tool_call("c1", "request_permissions", asking()),
        Turn::text("ok"),
    ]);
    let request = TurnRequest::new("save it elsewhere")
        .with_mode(PermissionMode::ReadOnly)
        .with_model(client);
    let mut handle = host.start_turn(request).await.unwrap();
    let events = drain(&mut handle).await;
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, TurnEvent::QuestionAsked { .. } | TurnEvent::ApprovalRequested { .. })),
        "{events:?}"
    );
    let answer = format!("{:?}", model.requests()[1].messages.last().unwrap());
    assert!(answer.contains("read-only"), "{answer}");
}

#[tokio::test]
async fn titles_skip_links_and_polite_leads_and_stay_short() {
    let w = world();
    for (asked, title) in [
        (
            "hello, can you fix https://example.com/x the login bug?",
            "Fix the login bug",
        ),
        (
            "Explain the difference between a mutex and a semaphore in great detail please and thank you",
            "Explain the difference between a mutex…",
        ),
        ("https://example.com/only-a-link", ""),
    ] {
        let (_m, client) = scripted(vec![Turn::text("ok")]);
        let mut handle = w
            .host
            .start_turn(TurnRequest::new(asked).with_model(client))
            .await
            .unwrap();
        let events = drain(&mut handle).await;
        let got = events.iter().find_map(|e| match e {
            TurnEvent::Titled { title } => Some(title.clone()),
            _ => None,
        });
        assert_eq!(got.unwrap_or_default(), title, "{asked}");
    }
}

#[tokio::test]
async fn each_model_call_reports_how_full_the_context_is_while_the_turn_runs() {
    use seshat_core_types::{Event, Message, StopReason, Usage};
    let w = world();
    let answered = |input: u64, cached: u64, output: u64| {
        Turn::new().event(Event::MessageFinished {
            message: Message::assistant("ok"),
            stop_reason: StopReason::EndTurn,
            usage: Usage {
                input_tokens: input,
                output_tokens: output,
                cache_read_tokens: cached,
                cache_write_tokens: 0,
            },
        })
    };
    let (_model, client) = scripted(vec![answered(1_200, 300, 50)]);
    let request = TurnRequest::new("How full is it?")
        .with_model(client)
        .with_context_budget(10_000);
    let mut handle = w.host.start_turn(request).await.unwrap();
    let events = drain(&mut handle).await;
    let reported: Vec<(u64, bool, u64, u64)> = events
        .iter()
        .filter_map(|event| match event {
            TurnEvent::ContextUsed {
                used,
                estimated,
                window,
                compact_at,
            } => Some((*used, *estimated, *window, *compact_at)),
            _ => None,
        })
        .collect();
    assert_eq!(reported.len(), 2, "{events:?}");
    let (estimate, estimated, window, compact_at) = reported[0];
    assert!(
        estimated && estimate > 0,
        "the request's size, estimated, before the call: {events:?}"
    );
    assert_eq!((window, compact_at), (10_000, 8_000));
    assert_eq!(
        reported[1],
        (1_550, false, 10_000, 8_000),
        "what the call read, cached or not, and wrote; the turn's budget and its threshold: {events:?}"
    );
    let finished_at = events
        .iter()
        .position(|e| matches!(e, TurnEvent::Finished { .. }))
        .unwrap();
    let reported_at = events
        .iter()
        .position(|e| matches!(e, TurnEvent::ContextUsed { .. }))
        .unwrap();
    assert!(reported_at < finished_at, "before the end of the turn");
}

#[tokio::test]
async fn natural_writing_turned_on_in_the_preferences_reaches_the_prompt_and_off_does_not() {
    let w = world();
    let mut systems = Vec::new();
    for on in [false, true] {
        w.host
            .settings()
            .set("preferences", &serde_json::json!({"natural_writing_enabled": on}))
            .unwrap();
        let (model, client) = scripted(vec![Turn::text("ok")]);
        let mut handle = w
            .host
            .start_turn(TurnRequest::new("hello").with_model(client))
            .await
            .unwrap();
        drain(&mut handle).await;
        systems.push(model.requests()[0].system.clone().unwrap());
    }
    assert!(!systems[0].contains("# Writing style: plain and human"), "off");
    assert!(systems[1].contains("# Writing style: plain and human"), "on");
}

#[tokio::test]
async fn a_model_the_catalog_does_not_know_gets_rich_answers_only_when_asked_for_and_without_a_family_turned_off() {
    // Its window is the host's default (128,000 tokens): below the 200,000 that turn them on by themselves (14.16c).
    let w = world();
    let mut systems = Vec::new();
    for prefs in [
        serde_json::json!({}),
        serde_json::json!({"rich_answers_enabled": true}),
        serde_json::json!({"rich_answers_enabled": true, "rich_families": {"charts": "off"}}),
    ] {
        w.host.settings().set("preferences", &prefs).unwrap();
        let (model, client) = scripted(vec![Turn::text("ok")]);
        let mut handle = w
            .host
            .start_turn(TurnRequest::new("hello").with_model(client))
            .await
            .unwrap();
        drain(&mut handle).await;
        systems.push(model.requests()[0].system.clone().unwrap());
    }
    assert!(
        !systems[0].contains("# Rich answers"),
        "not chosen: off for a small window"
    );
    assert!(
        systems[1].contains("# Rich answers") && systems[1].contains("- BarChart("),
        "asked for"
    );
    assert!(
        systems[2].contains("# Rich answers") && !systems[2].contains("- BarChart("),
        "the charts turned off"
    );
}

#[tokio::test]
async fn the_max_turns_preference_limits_the_model_calls_of_a_turn_and_the_default_is_not_fifty() {
    let w = world();
    // Calls to a tool that does not exist are answered with an error and the run goes on: only the limit ends it.
    let calls = |count: u32| -> Vec<Turn> {
        (0..count)
            .map(|n| Turn::tool_call(format!("c{n}"), "no_such_tool", json!({"n": n})))
            .collect()
    };
    w.host
        .settings()
        .set("preferences", &serde_json::json!({"max_turns": 2}))
        .unwrap();
    let (_m, client) = scripted(calls(5));
    let mut handle = w
        .host
        .start_turn(
            TurnRequest::new("go")
                .with_model(client)
                .with_mode(PermissionMode::Autonomous),
        )
        .await
        .unwrap();
    let ended = drain(&mut handle).await;
    assert!(
        ended.iter().any(|e| matches!(
            e,
            TurnEvent::Finished {
                stop: Stop::MaxTurns,
                turns: 2,
                ..
            }
        )),
        "{ended:?}"
    );

    // Without the preference, 60 calls are no reason to stop (the default was 50).
    w.host.settings().set("preferences", &serde_json::json!({})).unwrap();
    let mut turns = calls(60);
    turns.push(Turn::text("done"));
    let (_m, client) = scripted(turns);
    let mut handle = w
        .host
        .start_turn(
            TurnRequest::new("go")
                .with_model(client)
                .with_mode(PermissionMode::Autonomous),
        )
        .await
        .unwrap();
    let ended = drain(&mut handle).await;
    assert!(
        ended.iter().any(|e| matches!(
            e,
            TurnEvent::Finished {
                stop: Stop::Finished,
                turns: 61,
                ..
            }
        )),
        "{ended:?}"
    );
}

#[tokio::test]
async fn a_turn_whose_first_model_fails_goes_on_with_the_fallback_and_says_so() {
    let w = world();
    let (_first_model, first) = scripted(vec![
        Turn::new().error(seshat_core_types::ErrorKind::Auth, "the key was refused"),
    ]);
    let (_second_model, second) = scripted(vec![Turn::text("From the backup.")]);
    let mut handle = w
        .host
        .start_turn(
            TurnRequest::new("hello")
                .with_model(first)
                .with_fallback(second, "backup-model"),
        )
        .await
        .unwrap();
    let events = drain(&mut handle).await;
    assert!(
        events
            .iter()
            .any(|e| matches!(e, TurnEvent::FellBack { model, reason } if model == "backup-model" && reason.contains("refused"))),
        "{events:?}"
    );
    assert!(
        events.iter().any(|e| matches!(
            e,
            TurnEvent::Finished {
                stop: Stop::Finished,
                ..
            }
        )),
        "{events:?}"
    );
    let stored = w.host.sessions().get(&handle.session).await.unwrap().unwrap();
    assert!(stored.messages.last().unwrap().text().contains("From the backup."));
}
