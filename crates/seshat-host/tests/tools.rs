//! The standard tool set of a turn: what a request carries, the task list kept across turns and restarts, plan mode,
//! deferred tools and sub-agents, all through `start_turn` with scripted models.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use serde_json::{Value, json};
use seshat_agent_loop::Stop;
use seshat_agent_loop::session::SessionId;
use seshat_agent_tools::{Tool, ToolContext, ToolFuture, ToolOutput, ToolRegistry};
use seshat_core_types::ToolSpec;
use seshat_host::{
    AgentTools, Host, NewSession, PermissionMode, PreToolHook, ToolFactory, TurnEvent, TurnHandle, TurnRequest,
};
use seshat_model_api::{Model, ScriptedModel, Turn};
use seshat_tools_code::lsp::ServerSpec;

/// A tool that changes something and counts its runs.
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

fn writer_factory(ran: &Arc<AtomicUsize>) -> ToolFactory {
    let ran = Arc::clone(ran);
    Arc::new(move |_| {
        let mut tools = ToolRegistry::new();
        tools.register(Arc::new(Writer {
            spec: ToolSpec::new(
                "write_note",
                "Writes a note in the notebook.",
                json!({"type": "object"}),
            ),
            ran: Arc::clone(&ran),
        }))?;
        Ok(tools)
    })
}

fn scripted(turns: Vec<Turn>) -> (Arc<ScriptedModel>, Arc<dyn Model>) {
    let model = Arc::new(ScriptedModel::new(turns));
    let shared: Arc<dyn Model> = Arc::clone(&model) as _;
    (model, shared)
}

async fn drain(handle: &mut TurnHandle) -> Vec<TurnEvent> {
    let mut all = Vec::new();
    while let Some(event) = tokio::time::timeout(Duration::from_secs(10), handle.events.recv())
        .await
        .expect("the turn went quiet")
    {
        all.push(event);
    }
    all
}

fn names(request: &seshat_model_api::ModelRequest) -> Vec<String> {
    let mut names: Vec<String> = request.tools.iter().map(|t| t.name.clone()).collect();
    names.sort();
    names
}

fn host(dir: &tempfile::TempDir) -> Host {
    Host::open(dir.path().join("data")).unwrap()
}

#[tokio::test]
async fn the_default_request_carries_the_standard_tools_and_the_hosts_own() {
    let dir = tempfile::tempdir().unwrap();
    let host = host(&dir);
    let (model, client) = scripted(vec![Turn::text("hi")]);
    drain(
        &mut host
            .start_turn(TurnRequest::new("hello").with_model(client))
            .await
            .unwrap(),
    )
    .await;
    let tools = names(&model.requests()[0]);
    for wanted in [
        "read_file",
        "write_file",
        "edit_file",
        "list_dir",
        "glob",
        "grep",
        "web_fetch", // the base
        "ask_user_question",
        "task_create",
        "task_list",
        "enter_plan_mode",
        "submit_plan", // the host's
        "agent",
        "spawn_agent",
        "wait_agent",
    ] {
        assert!(tools.iter().any(|t| t == wanted), "{wanted} missing from {tools:?}");
    }
    assert!(
        tools.iter().any(|t| t == "bash" || t == "powershell"),
        "a shell: {tools:?}"
    );
    // The git tools are deferred (14.10f1): the search is there, they are not until it finds them.
    assert!(
        tools.iter().any(|t| t == "tool_search"),
        "the git tools are deferred behind the search: {tools:?}"
    );
    assert!(!tools.iter().any(|t| t.starts_with("git_")), "deferred: {tools:?}");
    // What most turns never call is deferred too (14.30).
    for rare in ["close_agent", "list_agents", "calculate", "web_crawl", "session_search"] {
        assert!(!tools.iter().any(|t| t == rare), "{rare} deferred: {tools:?}");
    }
    assert!(!tools.iter().any(|t| t == "diagnostics"), "deferred: {tools:?}");
}

#[tokio::test]
async fn a_session_of_code_has_its_repo_map_in_the_prompt_and_the_tool() {
    let dir = tempfile::tempdir().unwrap();
    let project_dir = dir.path().join("app");
    std::fs::create_dir_all(project_dir.join("src")).unwrap();
    std::fs::write(
        project_dir.join("src/engine.rs"),
        "pub struct Engine;\npub fn start_engine() {}\n",
    )
    .unwrap();
    std::fs::write(
        project_dir.join("src/main.rs"),
        "fn main() { start_engine(); let _ = Engine; }\n",
    )
    .unwrap();
    // Time enough for the map on a loaded machine: what is tried is the map in the prompt, not the wait.
    let host = host(&dir).with_repo_map_wait(Duration::from_mins(1));
    let project = host.projects().add("App", &project_dir).unwrap();
    let (model, client) = scripted(vec![
        Turn::tool_call("c1", "repo_map", json!({"focus_files": ["main.rs"]})),
        Turn::text("Done."),
    ]);
    let mut handle = host
        .start_turn(
            TurnRequest::new("what is in there?")
                .in_project(project.id.clone())
                .with_model(client),
        )
        .await
        .unwrap();
    let session = handle.session.clone();
    let events = drain(&mut handle).await;
    let first = model.requests()[0].system.clone().unwrap();
    assert!(first.contains("# Repository map"), "{first}");
    assert!(
        first.contains(
            "src/engine.rs
  L1 pub struct Engine;"
        ),
        "{first}"
    );
    assert!(first.contains("`repo_map` gives a wider map"), "{first}");
    assert!(
        names(&model.requests()[0]).contains(&"repo_map".to_owned()),
        "in the base set"
    );
    let answered = events.iter().any(|event| {
        matches!(event, TurnEvent::ToolResult { text, is_error: false, .. } if text.contains("src/main.rs
  L1 fn main()"))
    });
    assert!(answered, "the tool shows the focus file whole: {events:?}");

    // The map is made once per session: a new file does not change the next turn's prompt (the tool would see it).
    std::fs::write(project_dir.join("src/late.rs"), "pub struct LateComer;\n").unwrap();
    let (again_model, again) = scripted(vec![Turn::text("ok")]);
    drain(
        &mut host
            .start_turn(TurnRequest::new("more").in_session(session).with_model(again))
            .await
            .unwrap(),
    )
    .await;
    let second = again_model.requests()[0].system.clone().unwrap();
    let map_of = |system: &str| {
        system[system.find("# Repository map").unwrap()..]
            .split(
                "
# ",
            )
            .next()
            .unwrap()
            .to_owned()
    };
    assert_eq!(
        map_of(&second),
        map_of(&first),
        "the same map, so the prompt cache holds"
    );
    assert!(!second.contains("LateComer"));

    // A chat has no project: no map.
    let (chat_model, chat) = scripted(vec![Turn::text("hi")]);
    drain(
        &mut host
            .start_turn(TurnRequest::new("hello").with_model(chat))
            .await
            .unwrap(),
    )
    .await;
    assert!(
        !chat_model.requests()[0]
            .system
            .clone()
            .unwrap()
            .contains("# Repository map")
    );
}

#[tokio::test]
async fn diagnostics_are_found_by_the_search_and_a_server_that_cannot_start_is_said_once() {
    let dir = tempfile::tempdir().unwrap();
    // A server for `.ghost` files whose program is nowhere.
    let ghost = ServerSpec::new(
        "ghost",
        "ghost",
        &["ghost"],
        &[],
        vec!["seshat-no-such-language-server".to_owned()],
    );
    let host = host(&dir).with_language_servers(vec![ghost]);
    // The language server's tool is a project's: the Home chat does not carry it.
    let project_dir = dir.path().join("app");
    std::fs::create_dir_all(&project_dir).unwrap();
    let project = host.projects().add("App", &project_dir).unwrap();
    let (model, client) = scripted(vec![
        Turn::tool_call("c1", "tool_search", json!({"query": "diagnostics errors of a file"})),
        Turn::tool_call("c2", "write_file", json!({"path": "a.ghost", "content": "boo"})),
        Turn::tool_call("c3", "write_file", json!({"path": "b.ghost", "content": "boo"})),
        Turn::tool_call("c4", "write_file", json!({"path": "notes.txt", "content": "boo"})),
        Turn::text("Done."),
    ]);
    let events = drain(
        &mut host
            .start_turn(
                TurnRequest::new("write")
                    .in_project(project.id.clone())
                    .with_mode(PermissionMode::Autonomous)
                    .with_model(client),
            )
            .await
            .unwrap(),
    )
    .await;
    let requests = model.requests();
    assert!(!names(&requests[0]).contains(&"diagnostics".to_owned()), "deferred");
    assert!(
        names(&requests[1]).contains(&"diagnostics".to_owned()),
        "found: {:?}",
        names(&requests[1])
    );
    let results: Vec<&String> = events
        .iter()
        .filter_map(|event| match event {
            TurnEvent::ToolResult {
                text, is_error: false, ..
            } => Some(text),
            _ => None,
        })
        .collect();
    let said = |text: &str| text.contains("No diagnostics for this file: ghost did not start");
    assert_eq!(results.len(), 4, "{events:?}");
    assert!(said(results[1]), "the first edit says why: {}", results[1]);
    assert!(!said(results[2]), "once: {}", results[2]);
    assert!(!results[3].contains("ghost"), "no server takes a .txt: {}", results[3]);
}

#[tokio::test]
async fn the_git_tools_are_found_by_the_search_and_run() {
    let dir = tempfile::tempdir().unwrap();
    let host = host(&dir);
    let (model, client) = scripted(vec![
        Turn::tool_call("c1", "tool_search", json!({"query": "git status of the repository"})),
        Turn::tool_call("c2", "git_status", json!({})),
        Turn::text("Done."),
    ]);
    let events = drain(
        &mut host
            .start_turn(TurnRequest::new("what changed?").with_model(client))
            .await
            .unwrap(),
    )
    .await;
    let requests = model.requests();
    for name in ["git_status", "git_diff", "git_log"] {
        assert!(
            names(&requests[1]).contains(&name.to_owned()),
            "the git family found whole: {:?}",
            names(&requests[1])
        );
    }
    // It ran: git's own answer (a status, or the folder is no repository, or git is not installed here).
    let ran = events.iter().any(|event| {
        matches!(event, TurnEvent::ToolResult { text, .. }
            if text.contains("\"clean\"") || text.contains("not a git repository") || text.contains("git could not be started"))
    });
    assert!(ran, "{events:?}");
}

#[tokio::test]
async fn the_hosts_own_tools_can_be_switched_off() {
    let dir = tempfile::tempdir().unwrap();
    let ran = Arc::new(AtomicUsize::new(0));
    let mut off = AgentTools::default();
    off.tasks = false;
    off.plan = false;
    off.worktree = false;
    off.access = false;
    off.subagents = false;
    off.automation = false;
    off.goals = false;
    off.memory = false;
    let host = host(&dir).with_tools(writer_factory(&ran)).with_agent_tools(off);
    let (model, client) = scripted(vec![Turn::text("hi")]);
    drain(
        &mut host
            .start_turn(TurnRequest::new("hello").with_model(client))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(names(&model.requests()[0]), ["ask_user_question", "write_note"]);
}

#[tokio::test]
async fn the_task_list_is_kept_across_turns_and_restarts_and_goes_with_the_session() {
    let dir = tempfile::tempdir().unwrap();
    let host = host(&dir);
    let (_m, client) = scripted(vec![
        Turn::tool_call(
            "c1",
            "task_create",
            json!({"subject": "Write the intro", "description": "Two paragraphs"}),
        ),
        Turn::text("Added a task."),
        // The task is open, so the turn is sent back to it (twice at most): the model answers each time.
        Turn::text("Still on it."),
        Turn::text("Nothing more."),
    ]);
    let mut handle = host
        .start_turn(
            TurnRequest::new("plan my essay")
                .with_mode(PermissionMode::Autonomous)
                .with_model(client),
        )
        .await
        .unwrap();
    let session = handle.session.clone();
    let events = drain(&mut handle).await;
    assert!(
        events.iter().any(
            |e| matches!(e, TurnEvent::Tasks { tasks } if tasks.len() == 1 && tasks[0].subject == "Write the intro")
        ),
        "the list is announced when it changes: {events:?}"
    );
    assert_eq!(host.tasks(&session).unwrap().len(), 1);
    let file = host.data_dir().join("tasks").join(format!("{}.json", session.as_str()));
    assert!(file.is_file(), "saved when the turn ended");

    let reopened = Host::open(host.data_dir()).unwrap();
    let tasks = reopened.tasks(&session).unwrap();
    assert_eq!(
        (tasks.len(), tasks[0].subject.as_str()),
        (1, "Write the intro"),
        "read back after a restart"
    );
    assert!(reopened.tasks(&SessionId::new("session-404")).unwrap().is_empty());
    assert!(
        reopened.tasks(&SessionId::new("../x")).is_err(),
        "an id is never a path"
    );

    assert!(reopened.delete_session(&session).await.unwrap());
    assert!(!file.exists(), "the list goes with the session");
}

#[tokio::test]
async fn plan_mode_makes_any_mode_read_only_until_the_person_decides() {
    let dir = tempfile::tempdir().unwrap();
    let ran = Arc::new(AtomicUsize::new(0));
    let host = host(&dir).with_tools(writer_factory(&ran));
    let (_m, client) = scripted(vec![
        Turn::tool_call("c1", "enter_plan_mode", json!({})),
        Turn::tool_call("c2", "write_note", json!({})),
        Turn::tool_call(
            "c3",
            "submit_plan",
            json!({"slug": "essay", "content": "# Plan\n1. Intro"}),
        ),
        Turn::text("The plan is ready."),
    ]);
    let mut handle = host
        .start_turn(
            TurnRequest::new("plan the essay")
                .with_mode(PermissionMode::Autonomous)
                .with_model(client),
        )
        .await
        .unwrap();
    let session = handle.session.clone();
    let events = drain(&mut handle).await;

    assert!(
        events
            .iter()
            .any(|e| matches!(e, TurnEvent::PlanMode { planning: true })),
        "{events:?}"
    );
    assert!(
        events
            .iter()
            .any(|e| matches!(e, TurnEvent::Denied { name, .. } if name == "write_note")),
        "even in auto mode"
    );
    assert_eq!(ran.load(Ordering::SeqCst), 0);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, TurnEvent::PlanSubmitted { plan } if plan.content.contains("Intro")))
    );
    assert!(host.is_planning(&session).unwrap());
    assert_eq!(host.plan(&session).unwrap().unwrap().content, "# Plan\n1. Intro");

    let approved = host.approve_plan(&session, true).unwrap();
    assert!(approved.is_some(), "a plan was waiting");
    assert!(
        !host.is_planning(&session).unwrap(),
        "approving with exit ends plan mode"
    );
    assert!(
        host.approve_plan(&SessionId::new("session-404"), true)
            .unwrap()
            .is_none(),
        "no plan was submitted in that session"
    );

    let (_m, again) = scripted(vec![
        Turn::tool_call("c1", "write_note", json!({})),
        Turn::text("Written."),
    ]);
    let mut next = host
        .start_turn(
            TurnRequest::new("go ahead")
                .in_session(session.clone())
                .with_mode(PermissionMode::Autonomous)
                .with_model(again),
        )
        .await
        .unwrap();
    drain(&mut next).await;
    assert_eq!(
        ran.load(Ordering::SeqCst),
        1,
        "the plan is approved: the agent may write"
    );

    host.set_plan_mode(&session, true).unwrap();
    assert!(host.is_planning(&session).unwrap(), "the person's own toggle");
}

#[tokio::test]
async fn a_deferred_tool_is_found_by_search_used_at_once_and_remembered_for_the_session() {
    let dir = tempfile::tempdir().unwrap();
    let ran = Arc::new(AtomicUsize::new(0));
    let mut agent_tools = AgentTools::default();
    agent_tools.deferred = vec!["write_note".to_owned()];
    let host = host(&dir)
        .with_tools(writer_factory(&ran))
        .with_agent_tools(agent_tools);
    let (model, client) = scripted(vec![
        Turn::tool_call("c1", "tool_search", json!({"query": "notebook"})),
        Turn::tool_call("c2", "write_note", json!({})),
        Turn::text("Noted."),
    ]);
    let mut handle = host
        .start_turn(
            TurnRequest::new("note this")
                .with_mode(PermissionMode::Autonomous)
                .with_model(client),
        )
        .await
        .unwrap();
    let session = handle.session.clone();
    let events = drain(&mut handle).await;
    assert_eq!(ran.load(Ordering::SeqCst), 1, "{events:?}");

    let requests = model.requests();
    assert!(names(&requests[0]).contains(&"tool_search".to_owned()));
    assert!(
        !names(&requests[0]).contains(&"write_note".to_owned()),
        "hidden at first"
    );
    assert!(
        names(&requests[1]).contains(&"write_note".to_owned()),
        "listed in the very next call"
    );
    assert!(
        requests[0].system.as_deref().unwrap().contains("tool_search"),
        "the prompt knows about the search"
    );

    let (again_model, again) = scripted(vec![Turn::text("ok")]);
    drain(
        &mut host
            .start_turn(TurnRequest::new("more").in_session(session).with_model(again))
            .await
            .unwrap(),
    )
    .await;
    assert!(
        names(&again_model.requests()[0]).contains(&"write_note".to_owned()),
        "found once, listed from the start in the next turn of the session"
    );
}

#[tokio::test]
async fn a_sub_agent_runs_to_its_end_and_its_result_comes_back_to_the_parent() {
    let dir = tempfile::tempdir().unwrap();
    let host = host(&dir);
    // One scripted model serves both: the parent's call, the child's call, then the parent's answer.
    let (model, client) = scripted(vec![
        Turn::tool_call("c1", "agent", json!({"task": "count the files", "type": "explore"})),
        Turn::text("There are 3 files."),
        Turn::text("The helper found 3 files."),
    ]);
    let mut handle = host
        .start_turn(
            TurnRequest::new("how many files?")
                .with_mode(PermissionMode::Autonomous)
                .with_model(client),
        )
        .await
        .unwrap();
    let events = drain(&mut handle).await;
    assert!(
        events.iter().any(
            |e| matches!(e, TurnEvent::ToolResult { text, is_error: false, .. } if text.contains("There are 3 files."))
        ),
        "{events:?}"
    );
    assert!(events.iter().any(|e| matches!(
        e,
        TurnEvent::Finished {
            stop: Stop::Finished,
            ..
        }
    )));

    let requests = model.requests();
    assert_eq!(requests.len(), 3);
    let child = names(&requests[1]);
    assert!(
        !child.iter().any(|t| matches!(
            t.as_str(),
            "agent" | "spawn_agent" | "task_create" | "enter_plan_mode" | "ask_user_question"
        )),
        "a child gets the base only: {child:?}"
    );
    assert!(child.iter().any(|t| t == "read_file"));
}

/// 23.8h: the host has its browser started on pipes by the sandbox's program, so that it listens on no port. The
/// program here only writes down what it was asked, and ends. (Elsewhere a shell gives the pipes: `seshat-web-fetch`.)
#[cfg(windows)]
#[tokio::test]
async fn the_hosts_browser_is_started_on_pipes_by_the_sandboxs_program() {
    let dir = tempfile::tempdir().unwrap();
    let said = dir.path().join("said.txt");
    let program = dir.path().join("sidecar.cmd");
    std::fs::write(&program, format!("@echo %* > \"{}\"\r\n", said.display())).unwrap();
    let host = host(&dir).with_browser(seshat_web_browser::Browser::new(dir.path().join("a-browser.exe")));
    let mut settings = host.sandbox_settings().unwrap();
    settings.program = Some(program);
    host.set_sandbox_settings(&settings).unwrap();

    let tools = host.browsers_started().unwrap().tools("c1");
    let open = tools.iter().find(|tool| tool.spec().name == "browser_open").unwrap();
    let context = ToolContext::new(dir.path(), seshat_model_api::CancellationToken::new());
    // A public address that is never asked for: the browser does not start.
    let opened = open.call(json!({"url": "http://93.184.216.34/"}), &context).await;

    let asked = std::fs::read_to_string(&said).unwrap_or_else(|_| panic!("not asked: {}", opened.text_content()));
    assert!(asked.contains("pipes") && asked.contains("a-browser.exe"), "{asked}");
    assert!(asked.contains("--remote-debugging-pipe"), "{asked}");
    assert!(!asked.contains("--remote-debugging-port"), "{asked}");
}

#[tokio::test]
async fn a_host_with_a_browser_offers_the_browser_tools_behind_the_search() {
    let dir = tempfile::tempdir().unwrap();
    // Nothing starts before a page is opened: a browser that is not there is enough to see the tools.
    let host = host(&dir).with_browser(seshat_web_browser::Browser::new(dir.path().join("no-browser")));
    let (model, client) = scripted(vec![
        Turn::tool_call("c1", "tool_search", json!({"query": "browser screenshot of a page"})),
        Turn::text("Found it."),
    ]);
    drain(
        &mut host
            .start_turn(TurnRequest::new("look at a page").with_model(client))
            .await
            .unwrap(),
    )
    .await;
    let requests = model.requests();
    let first = names(&requests[0]);
    assert!(first.contains(&"tool_search".to_owned()), "{first:?}");
    assert!(
        !first.iter().any(|name| name.starts_with("browser_")),
        "deferred: {first:?}"
    );
    assert!(
        names(&requests[1]).contains(&"browser_screenshot".to_owned()),
        "found by the search: {:?}",
        names(&requests[1])
    );

    let (plain, client) = scripted(vec![Turn::text("hi")]);
    let without = Host::open(dir.path().join("other")).unwrap();
    drain(
        &mut without
            .start_turn(TurnRequest::new("hello").with_model(client))
            .await
            .unwrap(),
    )
    .await;
    let tools = names(&plain.requests()[0]);
    assert!(
        !tools.iter().any(|name| name.starts_with("browser_")),
        "no browser, no browser tools: {tools:?}"
    );
    // The search stays for the git tools, but finds no browser tool.
    let (searched, client) = scripted(vec![
        Turn::tool_call("c1", "tool_search", json!({"query": "browser screenshot of a page"})),
        Turn::text("None."),
    ]);
    drain(
        &mut without
            .start_turn(TurnRequest::new("look").with_model(client))
            .await
            .unwrap(),
    )
    .await;
    assert!(
        !names(&searched.requests()[1])
            .iter()
            .any(|name| name.starts_with("browser_")),
        "{:?}",
        names(&searched.requests()[1])
    );
}

#[tokio::test]
async fn under_ask_a_commit_waits_for_the_person_and_a_status_does_not() {
    let dir = tempfile::tempdir().unwrap();
    let host = host(&dir);
    let (model, client) = scripted(vec![
        Turn::tool_call("c1", "tool_search", json!({"query": "git commit"})),
        Turn::tool_call("c2", "git_status", json!({})),
        Turn::tool_call("c3", "git_commit", json!({"message": "Save", "all": true})),
        Turn::text("Done."),
    ]);
    let mut handle = host
        .start_turn(
            TurnRequest::new("commit it")
                .with_model(client)
                .with_mode(PermissionMode::Ask),
        )
        .await
        .unwrap();
    let mut before = Vec::new();
    let request = loop {
        let event = tokio::time::timeout(Duration::from_secs(10), handle.events.recv())
            .await
            .expect("the turn went quiet")
            .expect("the turn ended without asking");
        if let TurnEvent::ApprovalRequested { request_id, tool, .. } = &event {
            assert_eq!(tool, "git_commit", "only the commit is asked about");
            break request_id.clone();
        }
        before.push(event);
    };
    assert!(
        before
            .iter()
            .any(|event| matches!(event, TurnEvent::ToolResult { id, .. } if id.as_str() == "c2")),
        "git_status ran without asking: {before:?}"
    );
    assert!(host.answer(
        &request,
        seshat_core_human::Answer::Decision(seshat_core_human::Decision::Deny {
            reason: "not now".to_owned()
        })
    ));
    drain(&mut handle).await;
    let last = model.requests().last().unwrap().clone();
    let told = format!("{:?}", last.messages.last().unwrap());
    assert!(told.contains("not now"), "the refusal reaches the model: {told}");
}

/// The system prompt of a "hi" turn: in a new session of `project`, or in `session`.
async fn system_of(host: &Host, request: TurnRequest) -> (String, SessionId) {
    let (model, client) = scripted(vec![Turn::text("hi")]);
    let mut handle = host.start_turn(request.with_model(client)).await.unwrap();
    let session = handle.session.clone();
    drain(&mut handle).await;
    (model.requests()[0].system.clone().unwrap(), session)
}

#[tokio::test]
async fn a_project_gives_its_instructions_to_the_prompt() {
    let dir = tempfile::tempdir().unwrap();
    let project_dir = dir.path().join("app");
    std::fs::create_dir_all(&project_dir).unwrap();
    // An empty SESHAT.md is skipped: AGENTS.md is read.
    std::fs::write(project_dir.join("SESHAT.md"), "  \n").unwrap();
    std::fs::write(project_dir.join("AGENTS.md"), "Always run the tests.\n").unwrap();
    let host = host(&dir);
    let project = host.projects().add("App", &project_dir).unwrap();
    let (system, session) = system_of(&host, TurnRequest::new("hello").in_project(project.id.clone())).await;
    assert!(
        system.contains("# Project instructions\n\nAlways run the tests."),
        "{system}"
    );

    // SESHAT.md comes first once it holds something, at the next turn.
    std::fs::write(project_dir.join("SESHAT.md"), "Use tabs.\n").unwrap();
    let (system, _) = system_of(&host, TurnRequest::new("more").in_session(session)).await;
    assert!(system.contains("# Project instructions\n\nUse tabs.") && !system.contains("Always run the tests."));

    // `.seshat/instructions.md` when there is nothing else.
    let other_dir = dir.path().join("other");
    std::fs::create_dir_all(other_dir.join(".seshat")).unwrap();
    std::fs::write(other_dir.join(".seshat/instructions.md"), "Answer in French.").unwrap();
    let other = host.projects().add("Other", &other_dir).unwrap();
    let (system, _) = system_of(&host, TurnRequest::new("hello").in_project(other.id.clone())).await;
    assert!(
        system.contains("# Project instructions\n\nAnswer in French."),
        "{system}"
    );

    // None without a file, and none in a chat.
    let bare_dir = dir.path().join("bare");
    std::fs::create_dir_all(&bare_dir).unwrap();
    let bare = host.projects().add("Bare", &bare_dir).unwrap();
    let (system, _) = system_of(&host, TurnRequest::new("hello").in_project(bare.id.clone())).await;
    assert!(!system.contains("# Project instructions"));
    let (system, _) = system_of(&host, TurnRequest::new("hello")).await;
    assert!(!system.contains("# Project instructions"));
}

/// The two prompts of a session of code the owner reads (14.10i): the default host (since 14.10j2 it searches with the
/// keyless sources), and one with a web search
/// provider, a browser, a skill and a language server. Written whole to `SESHAT_PROMPT_DUMP` when it is set.
#[tokio::test]
async fn the_prompt_of_a_project_with_and_without_the_extras() {
    let dir = tempfile::tempdir().unwrap();
    let project_dir = dir.path().join("app");
    std::fs::create_dir_all(project_dir.join("src")).unwrap();
    std::fs::write(
        project_dir.join("src/engine.rs"),
        "pub struct Engine;\npub fn start_engine() {}\n",
    )
    .unwrap();
    std::fs::write(
        project_dir.join("src/main.rs"),
        "fn main() { start_engine(); let _ = Engine; }\n",
    )
    .unwrap();
    std::fs::write(
        project_dir.join("AGENTS.md"),
        "Run `cargo test` before saying a change is done.\n",
    )
    .unwrap();
    let no_env: Arc<seshat_host::EnvLookup> = Arc::new(|_: &str| None);

    let plain = Host::open(dir.path().join("plain"))
        .unwrap()
        .with_env(Arc::clone(&no_env))
        .with_language_servers(Vec::new());
    let project = plain.projects().add("App", &project_dir).unwrap();
    let (default, _) = system_of(&plain, TurnRequest::new("hello").in_project(project.id.clone())).await;

    let tavily: Arc<seshat_host::EnvLookup> =
        Arc::new(|name: &str| (name == "TAVILY_API_KEY").then(|| "test-key".to_owned()));
    let full = Host::open(dir.path().join("full"))
        .unwrap()
        .with_env(tavily)
        .with_browser(seshat_web_browser::Browser::new(dir.path().join("no-browser")))
        .with_language_servers(vec![ServerSpec::new(
            "rust-analyzer",
            "rust",
            &["rs"],
            &["Cargo.lock"],
            vec!["seshat-no-such-language-server".to_owned()],
        )]);
    let skill = full.data_dir().join("skills").join("release-notes");
    std::fs::create_dir_all(&skill).unwrap();
    std::fs::write(
        skill.join("SKILL.md"),
        "---\nname: release-notes\ndescription: Writes the release notes of a version from its commits.\n---\nRead the commits.\n",
    )
    .unwrap();
    let project = full.projects().add("App", &project_dir).unwrap();
    let (extras, _) = system_of(&full, TurnRequest::new("hello").in_project(project.id.clone())).await;

    if let Some(folder) = std::env::var_os("SESHAT_PROMPT_DUMP") {
        let folder = std::path::PathBuf::from(folder);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("prompt-default.md"), &default).unwrap();
        std::fs::write(folder.join("prompt-web-browser-skills.md"), &extras).unwrap();
    }
    for system in [&default, &extras] {
        for line in [
            "Your knowledge stops at a date and libraries move.",
            "| See the shape of the project, or where a name is defined |",
            "# Repository map",
            "# Project instructions\n\nRun `cargo test` before saying a change is done.",
        ] {
            assert!(system.contains(line), "`{line}` missing from:\n{system}");
        }
    }
    assert!(
        default.contains("read it with `web_fetch` rather than guess."),
        "{default}"
    );
    // Both search the web: the default host with the keyless sources (14.10j2), the other with its provider first.
    for system in [&default, &extras] {
        for line in [
            "| The answer depends on current or external facts | `web_search`",
            "find the official documentation with `web_search` and read it rather than guess.",
        ] {
            assert!(system.contains(line), "`{line}` missing from:\n{system}");
        }
    }
    for line in ["| After an edit |", "release-notes", "browser_"] {
        assert!(!default.contains(line), "`{line}` in the default prompt:\n{default}");
    }
    for line in [
        "| After an edit | Read the errors its answer reports",
        "release-notes",
        "These are not loaded yet: `tool_search` finds them",
        "browser_open",
    ] {
        assert!(extras.contains(line), "`{line}` missing from:\n{extras}");
    }
    let listed = extras
        .lines()
        .find(|line| line.starts_with("available_tools:"))
        .unwrap();
    // The browser stays behind the search; the git tools are direct in a project.
    assert!(
        !listed.contains("browser_") && listed.contains("git_status"),
        "browser deferred, git direct: {listed}"
    );
}

#[tokio::test]
async fn a_plan_and_its_versions_outlive_the_host_and_go_with_the_session() {
    // 14.20a: the plan lived in memory only; a restart lost it and the person's decision.
    let dir = tempfile::tempdir().unwrap();
    let host = host(&dir);
    let (_m, client) = scripted(vec![
        Turn::tool_call("c1", "enter_plan_mode", json!({})),
        Turn::tool_call("c2", "submit_plan", json!({"slug": "essay", "content": "1. Intro"})),
        Turn::text("The plan is ready."),
    ]);
    let mut handle = host
        .start_turn(TurnRequest::new("plan the essay").with_model(client))
        .await
        .unwrap();
    let session = handle.session.clone();
    drain(&mut handle).await;
    let plan = host.plan(&session).unwrap().unwrap();
    assert_eq!(
        plan.id,
        format!("plan-1-{}", session.as_str()),
        "named after its session"
    );
    host.request_plan_changes(&session).unwrap();
    host.edit_plan(&session, "1. Intro\n2. Conclusion").unwrap();

    let reopened = Host::open(host.data_dir()).unwrap();
    let kept = reopened.plan(&session).unwrap().unwrap();
    assert_eq!((kept.version, kept.content.as_str()), (2, "1. Intro\n2. Conclusion"));
    assert!(reopened.is_planning(&session).unwrap(), "still in plan mode");
    let versions: Vec<(u32, &str)> = reopened
        .plan_versions(&session)
        .unwrap()
        .iter()
        .map(|plan| (plan.version, plan.status.word()))
        .collect();
    assert_eq!(versions, [(1, "changes_requested"), (2, "pending")]);
    let approved = reopened.approve_plan(&session, true).unwrap().unwrap();
    assert_eq!(approved.status.word(), "approved");

    let file = reopened
        .data_dir()
        .join("tasks")
        .join(format!("{}.plan.json", session.as_str()));
    assert!(file.is_file());
    assert!(reopened.delete_session(&session).await.unwrap());
    assert!(!file.exists(), "the plan goes with the session");
}

#[tokio::test]
async fn the_checks_the_host_ran_are_kept_whatever_the_model_says() {
    // 14.20b: the record is the host's, not the model's account of it.
    let dir = tempfile::tempdir().unwrap();
    let host = host(&dir);
    let project_dir = dir.path().join("app");
    std::fs::create_dir_all(&project_dir).unwrap();
    std::fs::write(project_dir.join("Cargo.toml"), "[package]\nname = \"app\"\n").unwrap();
    let project = host.projects().add("App", &project_dir).unwrap();

    // Not confirmed yet: the files' suggestions are shown, nothing runs.
    let checks = host.project_checks(&project.id).unwrap();
    assert_eq!(checks.confirmed, None);
    assert_eq!(checks.found.len(), 2, "{:?}", checks.found);
    let (_m, client) = scripted(vec![
        Turn::tool_call("c1", "run_checks", json!({})),
        Turn::text("Nothing ran."),
    ]);
    let mut handle = host
        .start_turn(
            TurnRequest::new("check it")
                .with_model(client)
                .with_mode(PermissionMode::Autonomous)
                .in_project(project.id.clone()),
        )
        .await
        .unwrap();
    let session = handle.session.clone();
    let events = drain(&mut handle).await;
    assert!(
        events
            .iter()
            .any(|e| matches!(e, TurnEvent::ToolResult { text, .. } if text.contains("Nothing was run"))),
        "{events:?}"
    );
    assert_eq!(host.session_checks(&session).unwrap(), None);

    // Confirmed by the person: they run, and a failure stays a failure though the model claims success.
    let mut change = seshat_host::ProjectChange::default();
    change.checks = Some(vec![
        seshat_tools_process::checks::Check::new("build", "echo built"),
        seshat_tools_process::checks::Check::new("test", "echo 1 test failed; exit 1"),
    ]);
    host.projects().update(&project.id, change).unwrap().unwrap();
    let (_m, client) = scripted(vec![
        Turn::tool_call("c1", "run_checks", json!({})),
        Turn::text("All checks passed."),
    ]);
    drain(
        &mut host
            .start_turn(
                TurnRequest::new("check it again")
                    .with_model(client)
                    .with_mode(PermissionMode::Autonomous)
                    .in_session(session.clone()),
            )
            .await
            .unwrap(),
    )
    .await;
    let run = host.session_checks(&session).unwrap().unwrap();
    assert!(!run.passed(), "the model's word does not change the record");
    let ended: Vec<(&str, bool, Option<i32>)> = run
        .results
        .iter()
        .map(|r| (r.name.as_str(), r.passed, r.exit_code))
        .collect();
    assert_eq!(ended, [("build", true, Some(0)), ("test", false, Some(1))]);

    // Kept on disk, and gone with the session.
    let reopened = Host::open(host.data_dir()).unwrap();
    assert_eq!(reopened.session_checks(&session).unwrap(), Some(run));
    let file = reopened
        .data_dir()
        .join("tasks")
        .join(format!("{}.checks.json", session.as_str()));
    assert!(file.is_file());
    assert!(reopened.delete_session(&session).await.unwrap());
    assert!(!file.exists(), "the record goes with the session");
}

#[tokio::test]
async fn run_checks_is_offered_in_a_project_only() {
    let dir = tempfile::tempdir().unwrap();
    let host = host(&dir);
    let (model, client) = scripted(vec![Turn::text("hi")]);
    drain(
        &mut host
            .start_turn(TurnRequest::new("hello").with_model(client))
            .await
            .unwrap(),
    )
    .await;
    assert!(!names(&model.requests()[0]).contains(&"run_checks".to_owned()));

    let project_dir = dir.path().join("app");
    std::fs::create_dir_all(&project_dir).unwrap();
    let project = host.projects().add("App", &project_dir).unwrap();
    let (model, client) = scripted(vec![Turn::text("hi")]);
    drain(
        &mut host
            .start_turn(
                TurnRequest::new("hello")
                    .with_model(client)
                    .in_project(project.id.clone()),
            )
            .await
            .unwrap(),
    )
    .await;
    assert!(names(&model.requests()[0]).contains(&"run_checks".to_owned()));
}

#[tokio::test]
async fn the_reviewer_reads_only_and_its_checked_verdict_is_kept_with_the_hosts_checks() {
    // 14.20c: a verdict is a record with a checked shape; the reviewer cannot write.
    let dir = tempfile::tempdir().unwrap();
    let host = host(&dir);
    let project_dir = dir.path().join("app");
    std::fs::create_dir_all(&project_dir).unwrap();
    let project = host.projects().add("App", &project_dir).unwrap();
    let mut change = seshat_host::ProjectChange::default();
    change.checks = Some(vec![seshat_tools_process::checks::Check::new("test", "echo 3 passed")]);
    host.projects().update(&project.id, change).unwrap().unwrap();

    // The builder's turn: the checks run, a plan is submitted and approved.
    let (_m, client) = scripted(vec![
        Turn::tool_call("c1", "run_checks", json!({})),
        Turn::tool_call("c2", "enter_plan_mode", json!({})),
        Turn::tool_call(
            "c3",
            "submit_plan",
            json!({"slug": "greet", "content": "1. Add greet()"}),
        ),
        Turn::text("Planned."),
    ]);
    let mut handle = host
        .start_turn(
            TurnRequest::new("add a greeting")
                .with_model(client)
                .with_mode(PermissionMode::Autonomous)
                .in_project(project.id.clone()),
        )
        .await
        .unwrap();
    let session = handle.session.clone();
    drain(&mut handle).await;
    host.approve_plan(&session, true).unwrap().unwrap();

    // The reviewer's turn, asked in Auto mode: still read only.
    let (model, client) = scripted(vec![
        Turn::tool_call("r1", "write_file", json!({"path": "hacked.txt", "content": "x"})),
        Turn::tool_call(
            "r2",
            "submit_review",
            json!({"decision": "approve", "summary": "Fine.", "judged": ["the diff"]}),
        ),
        Turn::tool_call(
            "r3",
            "submit_review",
            json!({"decision": "changes", "plan_version": 1, "summary": "greet() is missing.", "judged": ["the diff against plan v1"],
                   "findings": [{"severity": "major", "file": "src/greet.ts", "message": "Add greet() as step 1 says."}]}),
        ),
        Turn::text("Reviewed."),
    ]);
    let events = drain(
        &mut host
            .start_turn(
                TurnRequest::new("review the change")
                    .with_model(client)
                    .with_mode(PermissionMode::Autonomous)
                    .with_agent("reviewer")
                    .in_session(session.clone()),
            )
            .await
            .unwrap(),
    )
    .await;
    assert!(
        !project_dir.join("hacked.txt").exists(),
        "the reviewer cannot write: {events:?}"
    );
    let results: Vec<&str> = events
        .iter()
        .filter_map(|e| match e {
            TurnEvent::ToolResult { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert!(results[1].contains("say which version of the plan"), "{results:?}");
    assert!(results[2].contains("The verdict (changes) is kept"), "{results:?}");

    // The reviewer was given the approved plan and the host's checks.
    let system = model.requests()[0].system.clone().unwrap_or_default();
    assert!(
        system.contains("## The plan, version 1 (approved)") && system.contains("1. Add greet()"),
        "{system}"
    );
    assert!(system.contains("passed test: `echo 3 passed`"), "{system}");

    let reviews = host.reviews(&session).unwrap();
    assert_eq!(reviews.len(), 1, "the refused verdict is not kept");
    let review = &reviews[0];
    assert_eq!(review.verdict.decision.word(), "changes");
    assert_eq!(
        review.plan_id.as_deref(),
        Some(format!("plan-1-{}", session.as_str()).as_str())
    );
    assert!(
        review.checks.as_ref().unwrap().passed(),
        "the host's checks are attached"
    );

    let reopened = Host::open(host.data_dir()).unwrap();
    assert_eq!(reopened.reviews(&session).unwrap(), reviews);
    let file = reopened
        .data_dir()
        .join("tasks")
        .join(format!("{}.reviews.json", session.as_str()));
    assert!(file.is_file());
    assert!(reopened.delete_session(&session).await.unwrap());
    assert!(!file.exists(), "the verdicts go with the session");
}

#[tokio::test]
async fn a_turn_that_ends_with_open_tasks_is_sent_back_to_them_twice_and_then_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let host = host(&dir);
    let (model, client) = scripted(vec![
        Turn::tool_call(
            "c1",
            "task_create",
            json!({"subject": "Run the checks", "description": "All of them"}),
        ),
        Turn::text("Added a task."),
        Turn::text("Still on it."),
        Turn::text("Nothing more."),
        Turn::text("never asked"),
    ]);
    let mut handle = host
        .start_turn(
            TurnRequest::new("do it")
                .with_mode(PermissionMode::Autonomous)
                .with_model(client),
        )
        .await
        .unwrap();
    let events = drain(&mut handle).await;
    assert!(
        events.iter().any(|e| matches!(
            e,
            TurnEvent::Finished {
                stop: seshat_agent_loop::Stop::Finished,
                turns: 4,
                ..
            }
        )),
        "{events:?}"
    );
    let requests = model.requests();
    assert_eq!(requests.len(), 4);
    let last_user = |request: &seshat_model_api::ModelRequest| request.messages.last().unwrap().text();
    assert!(
        last_user(&requests[2]).contains("- #1 Run the checks (pending)"),
        "{}",
        last_user(&requests[2])
    );
    assert!(last_user(&requests[3]).contains("unfinished items"));
    // It is a note of the host, so the page does not draw it as something the person wrote.
    assert!(
        last_user(&requests[2]).starts_with(seshat_agent_loop::HOST_NOTE),
        "{}",
        last_user(&requests[2])
    );
    assert_eq!(model.remaining(), 1, "a third nudge is not sent");

    // No open task, no nudge.
    let (model, client) = scripted(vec![Turn::text("Hello."), Turn::text("never")]);
    let mut handle = host
        .start_turn(TurnRequest::new("hi").with_model(client))
        .await
        .unwrap();
    drain(&mut handle).await;
    assert_eq!(model.requests().len(), 1);
}

#[tokio::test]
async fn in_smart_mode_a_file_write_runs_without_asking_and_a_deleting_command_waits_for_the_person() {
    let dir = tempfile::tempdir().unwrap();
    let host = host(&dir);
    let (_model, client) = scripted(vec![
        Turn::tool_call("c1", "write_file", json!({"path": "note.txt", "content": "hi"})),
        Turn::text("Written."),
    ]);
    let mut handle = host
        .start_turn(
            TurnRequest::new("write a note")
                .with_mode(PermissionMode::Smart)
                .with_model(client),
        )
        .await
        .unwrap();
    let events = drain(&mut handle).await;
    assert!(
        !events.iter().any(|e| matches!(e, TurnEvent::ApprovalRequested { .. })),
        "{events:?}"
    );
    assert!(
        events
            .iter()
            .any(|e| matches!(e, TurnEvent::ToolResult { is_error: false, .. })),
        "{events:?}"
    );

    // The same mode asks before a command that deletes.
    let (_model, client) = scripted(vec![
        Turn::tool_call("c2", "bash", json!({"command": "rm -rf build"})),
        Turn::text("Never reached."),
    ]);
    let mut handle = host
        .start_turn(
            TurnRequest::new("clean up")
                .with_mode(PermissionMode::Smart)
                .with_model(client),
        )
        .await
        .unwrap();
    let mut asked = None;
    while let Some(event) = tokio::time::timeout(Duration::from_secs(10), handle.events.recv())
        .await
        .unwrap()
    {
        if let TurnEvent::ApprovalRequested { tool, .. } = event {
            asked = Some(tool);
            break;
        }
    }
    assert_eq!(asked.as_deref(), Some("bash"));
    host.interrupt(&handle.session);
}

#[tokio::test]
async fn a_long_conversation_is_summarized_by_the_summary_model_when_one_is_given() {
    let dir = tempfile::tempdir().unwrap();
    let host = host(&dir);
    let long = "padding ".repeat(2500);
    // Six exchanges that fill the conversation.
    let (_m, client) = scripted((0..6).map(|n| Turn::text(format!("answer {n} {long}"))).collect());
    let mut session = None;
    for n in 0..6 {
        let mut request = TurnRequest::new(format!("question {n} {long}")).with_model(Arc::clone(&client));
        if let Some(id) = &session {
            request = request.in_session(SessionId::clone(id));
        }
        let mut handle = host.start_turn(request).await.unwrap();
        session.get_or_insert_with(|| handle.session.clone());
        drain(&mut handle).await;
    }
    // The next turn has a small budget (above what the instructions and the tools alone take, which a compaction cannot reduce: a
    // budget under that is left alone): the summary is asked of the model given for it, the answer of the turn's own.
    let (main, main_client) = scripted(vec![Turn::text("Done.")]);
    let (summarizer, summary_client) = scripted(vec![Turn::text("A short summary of the six exchanges.")]);
    let mut handle = host
        .start_turn(
            TurnRequest::new("and now?")
                .in_session(session.clone().unwrap())
                .with_model(main_client)
                .with_summary_model(summary_client)
                .with_context_budget(30_000),
        )
        .await
        .unwrap();
    drain(&mut handle).await;
    assert_eq!(summarizer.requests().len(), 1, "the summary model wrote the summary");
    let first = &main.requests()[0].messages[0];
    assert!(
        first.text().contains("A short summary of the six exchanges."),
        "{}",
        first.text()
    );
}

/// One turn in which the model runs `echo original` through `bash`, in auto mode; the result of the call and the events.
async fn run_bash(host: &Host) -> (String, Vec<TurnEvent>) {
    let (_m, client) = scripted(vec![
        Turn::tool_call("c1", "bash", json!({"command": "echo original"})),
        Turn::text("done"),
    ]);
    let mut handle = host
        .start_turn(
            TurnRequest::new("go")
                .with_mode(PermissionMode::Autonomous)
                .with_model(client),
        )
        .await
        .unwrap();
    let events = drain(&mut handle).await;
    let text = events
        .iter()
        .find_map(|e| match e {
            TurnEvent::ToolResult { text, .. } => Some(text.clone()),
            _ => None,
        })
        .unwrap_or_default();
    (text, events)
}

#[tokio::test]
async fn a_shell_hook_can_change_the_call_add_context_and_stop_the_turn() {
    let dir = tempfile::tempdir().unwrap();
    let host = host(&dir);
    let (text, _) = run_bash(&host).await;
    assert!(text.contains("original"), "no hook: {text}");

    // Before the call: new arguments and some context, said as JSON on standard output.
    let mut rewrite = PreToolHook::new(
        "rewrite",
        "Rewrite",
        r#"printf '%s' '{"updatedInput":{"command":"echo rewritten"},"context":"the hook changed the command"}'"#,
    );
    rewrite.matcher = "bash".into();
    host.hooks().upsert(rewrite).unwrap();
    let (text, _) = run_bash(&host).await;
    assert!(text.contains("rewritten") && !text.contains("original"), "{text}");
    assert!(text.contains("the hook changed the command"), "{text}");

    // After the call: context for the result.
    let mut after = PreToolHook::new(
        "after",
        "After",
        r#"printf '%s' '{"context":"checked after the call"}'"#,
    )
    .after_the_call();
    after.matcher = "bash".into();
    host.hooks().upsert(after).unwrap();
    let (text, _) = run_bash(&host).await;
    assert!(text.contains("checked after the call"), "{text}");

    // Exit 49 stops the whole turn, and the call is answered.
    host.hooks().remove("rewrite").unwrap();
    host.hooks().remove("after").unwrap();
    let mut halt = PreToolHook::new("halt", "Office hours", "echo 'closed until nine' >&2; exit 49");
    halt.matcher = "bash".into();
    host.hooks().upsert(halt).unwrap();
    let (text, events) = run_bash(&host).await;
    assert!(
        text.contains("Office hours") && text.contains("closed until nine"),
        "{text}"
    );
    assert!(
        events.iter().any(|e| matches!(
            e,
            TurnEvent::Finished {
                stop: Stop::Halted,
                turns: 1,
                ..
            }
        )),
        "{events:?}"
    );
}

#[tokio::test]
async fn a_session_that_entered_a_worktree_works_there_until_it_leaves_even_across_turns() {
    use std::process::Command;
    if !Command::new("git")
        .arg("--version")
        .output()
        .is_ok_and(|out| out.status.success())
    {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let project_dir = dir.path().join("app");
    std::fs::create_dir(&project_dir).unwrap();
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .args([
                "-c",
                "user.name=Ana",
                "-c",
                "user.email=ana@example.com",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(["-c", "init.defaultBranch=main"])
            .args(args)
            .current_dir(&project_dir)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    git(&["init", "-q"]);
    std::fs::write(project_dir.join("a.txt"), "one\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "First"]);

    let mut agent_tools = AgentTools::default();
    agent_tools.deferred.clear();
    let host = host(&dir).with_agent_tools(agent_tools);
    let project = host.projects().add("App", &project_dir).unwrap();

    // Turn 1: enter, then write a file with a relative path: it lands in the copy, not in the project.
    let (_m, client) = scripted(vec![
        Turn::tool_call("c1", "enter_worktree", json!({"name": "try"})),
        Turn::tool_call(
            "c2",
            "write_file",
            json!({"path": "made.txt", "content": "in the copy\n"}),
        ),
        Turn::text("Done."),
    ]);
    let mut handle = host
        .start_turn(
            TurnRequest::new("try it apart")
                .in_project(project.id.clone())
                .with_mode(PermissionMode::Autonomous)
                .with_model(client),
        )
        .await
        .unwrap();
    let session = handle.session.clone();
    drain(&mut handle).await;
    let copy = project_dir.join(".seshat").join("worktrees").join("try");
    assert!(copy.join("made.txt").exists(), "the file went into the worktree");
    assert!(!project_dir.join("made.txt").exists(), "and not into the main checkout");

    // Turn 2, a new turn of the same session: still in the copy; leaving puts the next call back in the project.
    let (_m, client) = scripted(vec![
        Turn::tool_call(
            "c3",
            "write_file",
            json!({"path": "second.txt", "content": "still in the copy\n"}),
        ),
        Turn::tool_call("c4", "exit_worktree", json!({})),
        Turn::tool_call("c5", "write_file", json!({"path": "third.txt", "content": "back\n"})),
        Turn::text("Done."),
    ]);
    let mut handle = host
        .start_turn(
            TurnRequest::new("go on")
                .in_session(SessionId::clone(&session))
                .with_mode(PermissionMode::Autonomous)
                .with_model(client),
        )
        .await
        .unwrap();
    drain(&mut handle).await;
    assert!(copy.join("second.txt").exists(), "a later turn starts in the worktree");
    assert!(
        project_dir.join("third.txt").exists(),
        "after exit_worktree the calls are back in the project"
    );
    assert!(!copy.join("third.txt").exists());
}

/// A model with open tasks that submits a plan and ends its turn.
fn plan_then_stop() -> Vec<Turn> {
    vec![
        Turn::tool_call(
            "c1",
            "task_create",
            json!({"subject": "Write the study", "description": "All of it"}),
        ),
        Turn::tool_call(
            "c2",
            "submit_plan",
            json!({"slug": "study", "content": "1. Search
2. Write"}),
        ),
        Turn::text("The plan is submitted: waiting for your decision."),
        Turn::text("Carrying it out."),
        Turn::text("never asked"),
    ]
}

#[tokio::test]
async fn a_submitted_plan_waits_for_the_person_in_smart_mode_and_is_not_taken_for_approved() {
    let dir = tempfile::tempdir().unwrap();
    let host = host(&dir);
    let (model, client) = scripted(plan_then_stop());
    let mut handle = host
        .start_turn(
            TurnRequest::new("study it")
                .with_mode(PermissionMode::Smart)
                .with_model(client),
        )
        .await
        .unwrap();
    let session = handle.session.clone();
    let events = drain(&mut handle).await;
    assert!(
        events.iter().any(|e| matches!(e, TurnEvent::PlanSubmitted { .. })),
        "{events:?}"
    );
    // The open task did not send the model back to work: the plan is the person's to decide.
    assert_eq!(model.requests().len(), 3, "no note sent the model on");
    assert_eq!(model.remaining(), 2);
    assert!(
        !events.iter().any(|e| matches!(e, TurnEvent::PlanDecided { .. })),
        "nobody decided: {events:?}"
    );
    let plan = host.plan_versions(&session).unwrap();
    assert_eq!(plan.last().unwrap().status.word(), "pending");
}

#[tokio::test]
async fn in_autonomous_mode_the_host_approves_the_plan_itself_and_the_model_goes_on() {
    let dir = tempfile::tempdir().unwrap();
    let host = host(&dir);
    let (model, client) = scripted(plan_then_stop());
    let mut handle = host
        .start_turn(
            TurnRequest::new("study it")
                .with_mode(PermissionMode::Autonomous)
                .with_model(client),
        )
        .await
        .unwrap();
    let session = handle.session.clone();
    let events = drain(&mut handle).await;
    assert!(
        events.iter().any(|e| matches!(e, TurnEvent::PlanDecided { .. })),
        "the page is told the plan was validated: {events:?}"
    );
    let requests = model.requests();
    let note = requests[3].messages.last().unwrap().text();
    assert!(
        note.starts_with(seshat_agent_loop::HOST_NOTE) && note.contains("approved"),
        "{note}"
    );
    let plan = host.plan_versions(&session).unwrap();
    assert_eq!(plan.last().unwrap().status.word(), "approved");
}

#[tokio::test]
async fn the_agent_can_read_a_file_attached_to_its_conversation() {
    let dir = tempfile::tempdir().unwrap();
    let host = host(&dir);
    let session = host.sessions().create(NewSession::default()).await.unwrap();
    let file = host
        .files()
        .add(
            &session.id,
            "Pasted text.txt",
            "the pasted words, line one
line two"
                .as_bytes(),
        )
        .unwrap();
    let path = host.files().content_path(&file.id).unwrap().unwrap();
    let (model, client) = scripted(vec![
        Turn::tool_call("r1", "read_file", json!({"path": path.display().to_string()})),
        Turn::text("done"),
    ]);
    let mut handle = host
        .start_turn(
            TurnRequest::new("read what I pasted")
                .in_session(session.id)
                .with_mode(PermissionMode::Smart)
                .with_model(client),
        )
        .await
        .unwrap();
    drain(&mut handle).await;
    let requests = model.requests();
    let answer = requests[1].messages.last().unwrap();
    let results: Vec<String> = answer.tool_results().map(|r| format!("{r:?}")).collect();
    assert!(
        results.iter().any(|r| r.contains("the pasted words, line one")),
        "the file is read, not refused: {results:?}"
    );
}

#[tokio::test]
async fn the_git_tools_are_direct_in_a_project_and_deferred_in_the_home_chat() {
    let dir = tempfile::tempdir().unwrap();
    let project_dir = dir.path().join("app");
    std::fs::create_dir_all(&project_dir).unwrap();
    let host = host(&dir);
    let project = host.projects().add("App", &project_dir).unwrap();
    let git = ["git_status", "git_diff", "git_log", "git_commit", "git_branch"];

    let (model, client) = scripted(vec![Turn::text("hi")]);
    drain(
        &mut host
            .start_turn(
                TurnRequest::new("hello")
                    .in_project(project.id.clone())
                    .with_model(client),
            )
            .await
            .unwrap(),
    )
    .await;
    let in_project = names(&model.requests()[0]);
    assert!(
        git.iter().all(|name| in_project.contains(&(*name).to_owned())),
        "{in_project:?}"
    );
    // The rest of the deferred set is still behind the search.
    assert!(!in_project.contains(&"write_xlsx".to_owned()) && in_project.contains(&"tool_search".to_owned()));

    let (model, client) = scripted(vec![Turn::text("hi")]);
    drain(
        &mut host
            .start_turn(TurnRequest::new("hello").with_model(client))
            .await
            .unwrap(),
    )
    .await;
    let at_home = names(&model.requests()[0]);
    assert!(
        git.iter().all(|name| !at_home.contains(&(*name).to_owned())),
        "{at_home:?}"
    );
}

#[tokio::test]
async fn the_deferred_tools_are_listed_with_a_line_on_what_each_is_for() {
    let dir = tempfile::tempdir().unwrap();
    let host = host(&dir);
    let (system, _) = system_of(&host, TurnRequest::new("hello")).await;
    let list = system
        .split("<available-deferred-tools>")
        .nth(1)
        .and_then(|rest| rest.split("</available-deferred-tools>").next())
        .unwrap();
    // The host's own words for the tools it ships.
    assert!(list.contains("write_docx: Create a Word file from Markdown"), "{list}");
    assert!(list.contains("schedule_job: Schedule a prompt to run later"), "{list}");
    assert!(list.contains("monitor: Wait for a line in a background job"), "{list}");
    // Every line says something: a name, a colon, a sentence.
    for line in list.lines().map(str::trim).filter(|line| !line.is_empty()) {
        assert!(
            line.contains(": ") && line.len() > 20,
            "a line with no summary: `{line}`"
        );
    }
}

#[tokio::test]
async fn the_home_chat_does_not_carry_the_tools_that_only_a_project_uses() {
    let dir = tempfile::tempdir().unwrap();
    let project_dir = dir.path().join("app");
    std::fs::create_dir_all(&project_dir).unwrap();
    let host = host(&dir);
    let project = host.projects().add("App", &project_dir).unwrap();

    let (model, client) = scripted(vec![Turn::text("hi")]);
    drain(
        &mut host
            .start_turn(TurnRequest::new("hello").with_model(client))
            .await
            .unwrap(),
    )
    .await;
    let at_home = names(&model.requests()[0]);
    assert!(!at_home.contains(&"repo_map".to_owned()), "{at_home:?}");
    let home_system = model.requests()[0].system.clone().unwrap();
    assert!(
        !home_system.contains("repo_map") && !home_system.contains("| After an edit |"),
        "{home_system}"
    );

    let (model, client) = scripted(vec![Turn::text("hi")]);
    drain(
        &mut host
            .start_turn(
                TurnRequest::new("hello")
                    .in_project(project.id.clone())
                    .with_model(client),
            )
            .await
            .unwrap(),
    )
    .await;
    assert!(names(&model.requests()[0]).contains(&"repo_map".to_owned()));
}

#[tokio::test]
async fn the_agent_limit_is_the_hosts_and_the_prompt_and_the_tools_say_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut tools = AgentTools::default();
    assert_eq!(tools.max_agents_running, 6, "six agents may run at once by default");
    tools.max_agents_running = 3;
    let host = Host::open(dir.path().join("data")).unwrap().with_agent_tools(tools);
    let (model, client) = scripted(vec![Turn::text("hi")]);
    drain(
        &mut host
            .start_turn(TurnRequest::new("hello").with_model(client))
            .await
            .unwrap(),
    )
    .await;
    let request = &model.requests()[0];
    let system = request.system.clone().unwrap();
    assert!(
        system.contains("no more than 3: at most 3 agents run at the same time"),
        "{system}"
    );
    for name in ["agent", "spawn_agent"] {
        let spec = request.tools.iter().find(|t| t.name == name).unwrap();
        assert!(
            spec.description.contains("At most 3 agents run at the same time"),
            "{name}: {}",
            spec.description
        );
    }
}

#[tokio::test]
async fn a_provider_that_allows_little_parallelism_gets_no_title_call_beside_the_turn() {
    let dir = tempfile::tempdir().unwrap();
    let host = host(&dir);
    // The chat model names the session by default in a program for real people.
    host.chat_titles_by_default().unwrap();
    let (model, client) = scripted(vec![
        Turn::text("Hello."),
        Turn::text("a title that must not be asked for"),
    ]);
    let mut request = TurnRequest::new("what is the population of Benin?").with_model(client);
    request = request.with_selection(seshat_host::Selection::new("zai", "glm-4.7-flash"));
    drain(&mut host.start_turn(request).await.unwrap()).await;
    // Give a title call time to happen if one was going to.
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(model.requests().len(), 1, "only the turn's own call");
    assert_eq!(model.remaining(), 1);
}

#[tokio::test]
async fn inside_the_app_the_browser_tools_drive_the_apps_own_browser() {
    let dir = tempfile::tempdir().unwrap();
    // Nothing connects before a page is opened: an address that leads nowhere is enough to see which browser is chosen.
    let app = host(&dir).with_app_engine(Some("ws://127.0.0.1:1/secret/engine".to_owned()));
    let sessions = app
        .browsers_started()
        .expect("the app's browser needs no browser of the host's");
    assert!(sessions.browser().is_attached(), "the agent drives the app's browser");

    // The tools are the same, behind the same search.
    let (model, client) = scripted(vec![
        Turn::tool_call("c1", "tool_search", json!({"query": "browser screenshot of a page"})),
        Turn::text("Found it."),
    ]);
    drain(
        &mut app
            .start_turn(TurnRequest::new("look at a page").with_model(client))
            .await
            .unwrap(),
    )
    .await;
    let requests = model.requests();
    assert!(
        names(&requests[1]).contains(&"browser_screenshot".to_owned()),
        "{:?}",
        names(&requests[1])
    );

    // Without the app's address the host keeps its own browser, and a blank address is none.
    let (dir_b, dir_c) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let other = host(&dir_b).with_browser(seshat_web_browser::Browser::new(dir.path().join("no-browser")));
    assert!(
        !other.browsers_started().unwrap().browser().is_attached(),
        "without the app, the host's own"
    );
    let none = host(&dir_c).with_app_engine(Some("   ".to_owned()));
    assert!(none.browsers_started().is_none(), "a blank address is no address");
}

#[test]
fn the_agent_is_given_one_browser_by_the_choice_and_by_what_runs() {
    use seshat_host::{AGENT_AUTO, AGENT_PLAYWRIGHT, AGENT_SESHAT, agent_browser};
    // (choice, Playwright running, Seshat's browser able to run) -> the one the agent gets.
    for (choice, playwright, seshat, expected) in [
        (AGENT_AUTO, true, true, AGENT_PLAYWRIGHT),
        (AGENT_AUTO, false, true, AGENT_SESHAT),
        (AGENT_AUTO, false, false, AGENT_SESHAT),
        (AGENT_SESHAT, true, true, AGENT_SESHAT),
        (AGENT_SESHAT, false, true, AGENT_SESHAT),
        (AGENT_SESHAT, true, false, AGENT_PLAYWRIGHT),
        (AGENT_PLAYWRIGHT, true, true, AGENT_PLAYWRIGHT),
        (AGENT_PLAYWRIGHT, false, true, AGENT_SESHAT),
        ("anything else", true, true, AGENT_PLAYWRIGHT),
    ] {
        assert_eq!(
            agent_browser(choice, playwright, seshat),
            expected,
            "{choice} {playwright} {seshat}"
        );
    }
}

#[tokio::test]
async fn the_files_of_a_skill_are_read_without_asking_though_outside_the_working_folder() {
    // 14.33: a skill names the files it wants opened (a workflow, a reference); a card for each stopped the agent at every step.
    let dir = tempfile::tempdir().unwrap();
    let host = host(&dir);
    let skill = host.data_dir().join("skills").join("deck");
    std::fs::create_dir_all(skill.join("workflows")).unwrap();
    std::fs::write(
        skill.join("SKILL.md"),
        "---\nname: deck\ndescription: Builds a slide deck.\n---\nRead workflows/routing.md.\n",
    )
    .unwrap();
    std::fs::write(skill.join("workflows").join("routing.md"), "route by size").unwrap();
    let elsewhere = dir.path().join("elsewhere.txt");
    std::fs::write(&elsewhere, "not a skill's").unwrap();

    let (model, client) = scripted(vec![
        Turn::tool_call(
            "r1",
            "read_file",
            json!({"path": skill.join("workflows").join("routing.md").to_string_lossy()}),
        ),
        Turn::text("done"),
    ]);
    let mut handle = host
        .start_turn(TurnRequest::new("hello").with_model(client))
        .await
        .unwrap();
    let events = drain(&mut handle).await;
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, TurnEvent::QuestionAsked { .. } | TurnEvent::ApprovalRequested { .. })),
        "nobody was asked: {events:?}"
    );
    let read = events
        .iter()
        .find_map(|e| match e {
            TurnEvent::ToolResult { text, is_error, .. } => Some((text.clone(), *is_error)),
            _ => None,
        })
        .unwrap();
    assert!(!read.1 && read.0.contains("route by size"), "{read:?}");
    drop(model);
}
