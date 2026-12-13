//! Skills, memory, the sandbox and hooks: what is set, and what a turn then does with it.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use serde_json::{Value, json};
use seshat_agent_loop::session::SessionId;
use seshat_agent_memory::{Category, Memories, MemoryRecords, NewMemory, Origin, Scope};
use seshat_agent_skills::SKILL_TOOL;
use seshat_agent_tools::{Tool, ToolContext, ToolFuture, ToolOutput, ToolRegistry};
use seshat_core_types::{ErrorKind, ToolSpec};
use seshat_host::{
    ConflictMode, FolderRepair, FolderState, Host, MemorySettings, PermissionMode, PreToolHook, SandboxSettings,
    ToolFactory, TurnEvent, TurnHandle, TurnRequest,
};
use seshat_model_api::{Model, ModelRequest, ScriptedModel, Turn};

fn scripted(turns: Vec<Turn>) -> (Arc<ScriptedModel>, Arc<dyn Model>) {
    let model = Arc::new(ScriptedModel::new(turns));
    let shared: Arc<dyn Model> = Arc::clone(&model) as _;
    (model, shared)
}

async fn drain(handle: &mut TurnHandle) -> Vec<TurnEvent> {
    let mut all = Vec::new();
    while let Some(event) = tokio::time::timeout(Duration::from_secs(20), handle.events.recv())
        .await
        .expect("the turn went quiet")
    {
        all.push(event);
    }
    all
}

fn names(request: &ModelRequest) -> Vec<String> {
    request.tools.iter().map(|t| t.name.clone()).collect()
}

/// The first request of a plain "hi" turn, in a new session or in `session`.
async fn first_request(host: &Host, request: TurnRequest) -> ModelRequest {
    let (model, client) = scripted(vec![Turn::text("hi")]);
    drain(&mut host.start_turn(request.with_model(client)).await.unwrap()).await;
    model.requests().remove(0)
}

fn write_skill(root: &Path, name: &str, description: &str, body: &str) {
    let dir = root.join(name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("SKILL.md"),
        format!("---\nname: {name}\ndescription: {description}\n---\n{body}\n"),
    )
    .unwrap();
}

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
            spec: ToolSpec::new("write_note", "Writes a note.", json!({"type": "object"})),
            ran: Arc::clone(&ran),
        }))?;
        Ok(tools)
    })
}

// ---- skills ----

#[tokio::test]
async fn skills_are_found_offered_started_and_can_be_turned_off() {
    let dir = tempfile::tempdir().unwrap();
    let host = Host::open(dir.path().join("data")).unwrap();
    write_skill(
        &host.data_dir().join("skills"),
        "pdf-notes",
        "Turns a PDF into short study notes.",
        "Read the PDF, then write notes.",
    );
    let (listed, problems) = host.skills().list().unwrap();
    assert_eq!(listed.len(), 1);
    assert!(listed[0].enabled && listed[0].description.contains("study notes") && problems.is_empty());

    let request = first_request(&host, TurnRequest::new("hello")).await;
    assert!(names(&request).contains(&SKILL_TOOL.to_owned()));
    let system = request.system.as_deref().unwrap();
    assert!(
        system.contains("pdf-notes") && system.contains("Turns a PDF into short study notes."),
        "{system}"
    );

    let (_m, client) = scripted(vec![
        Turn::tool_call("c1", SKILL_TOOL, json!({"name": "pdf-notes"})),
        Turn::text("Started."),
    ]);
    let mut handle = host
        .start_turn(TurnRequest::new("use the skill").with_model(client))
        .await
        .unwrap();
    let events = drain(&mut handle).await;
    assert!(
        events.iter().any(|e| matches!(e, TurnEvent::ToolResult { text, is_error: false, .. } if text.contains("Read the PDF, then write notes."))),
        "{events:?}"
    );

    // Another folder, a broken skill that is reported, and a skill turned off.
    let more = dir.path().join("more");
    write_skill(&more, "translate", "Translates text.", "Translate it.");
    std::fs::create_dir_all(more.join("broken")).unwrap();
    std::fs::write(more.join("broken").join("SKILL.md"), "no header at all").unwrap();
    host.skills().set_folders(std::slice::from_ref(&more)).unwrap();
    let (listed, problems) = host.skills().list().unwrap();
    assert_eq!(
        listed.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
        ["pdf-notes", "translate"]
    );
    assert_eq!(problems.len(), 1, "{problems:?}");

    host.skills().set_enabled("pdf-notes", false).unwrap();
    assert!(
        !host
            .skills()
            .list()
            .unwrap()
            .0
            .iter()
            .find(|s| s.name == "pdf-notes")
            .unwrap()
            .enabled,
        "still listed"
    );
    let request = first_request(&host, TurnRequest::new("hello")).await;
    let system = request.system.as_deref().unwrap();
    assert!(
        !system.contains("pdf-notes") && system.contains("translate"),
        "{system}"
    );
    host.skills().set_enabled("translate", false).unwrap();
    let request = first_request(&host, TurnRequest::new("hello")).await;
    assert!(
        !names(&request).contains(&SKILL_TOOL.to_owned()),
        "no skill on: no skill tool"
    );
    host.skills().set_enabled("pdf-notes", true).unwrap();
    assert!(host.skills().set_enabled(" ", true).is_err());
}

// ---- memory ----

fn remembered() -> Arc<MemoryRecords> {
    Arc::new(MemoryRecords::new())
}

#[tokio::test]
async fn memory_is_recalled_by_default_and_only_the_extraction_is_opt_in() {
    let dir = tempfile::tempdir().unwrap();
    let store = remembered();
    store
        .add(NewMemory::new(
            Scope::User("local".into()),
            Category::Project,
            "project",
            "Lyon trip: prefers trains over planes",
            Origin::Inferred,
        ))
        .await
        .unwrap();
    store
        .add(NewMemory::new(
            Scope::User("someone else".into()),
            Category::Project,
            "project",
            "Lyon trip: flies business",
            Origin::Inferred,
        ))
        .await
        .unwrap();
    let host = Host::open(dir.path().join("data")).unwrap().with_memory_store(store);
    let settings = host.memory_settings().unwrap();
    assert_eq!(settings, MemorySettings::default());
    assert!(
        settings.enabled && !settings.auto_extract,
        "recall on, the extraction opt-in (14.18d2c)"
    );

    let mut off = MemorySettings::on();
    off.enabled = false;
    host.set_memory_settings(&off).unwrap();
    let off = first_request(&host, TurnRequest::new("plan the Lyon trip")).await;
    assert!(
        !off.system.as_deref().unwrap().contains("prefers trains over planes"),
        "memory turned off is not recalled"
    );

    host.set_memory_settings(&MemorySettings::on()).unwrap();
    let on = first_request(&host, TurnRequest::new("plan the Lyon trip")).await;
    assert!(
        on.system.as_deref().unwrap().contains("prefers trains over planes"),
        "{:?}",
        on.system
    );
    assert!(
        !on.system.as_deref().unwrap().contains("flies business"),
        "another person's memory stays out"
    );
    assert_eq!(host.memories().await.unwrap().len(), 1);

    // What the person writes is theirs and stated, whatever scope it named; deleting it takes it out.
    let written = host
        .keep_memory(NewMemory::new(
            Scope::User("someone else".into()),
            Category::Semantic,
            "preference",
            "Answer in French.",
            Origin::Inferred,
        ))
        .await
        .unwrap();
    assert_eq!(
        (&written.scope, &written.origin),
        (&Scope::User("local".into()), &Origin::Stated)
    );
    assert_eq!(host.memories().await.unwrap().len(), 2);
    assert!(host.forget_memory(written.id).await.unwrap());
    assert!(!host.forget_memory(written.id).await.unwrap(), "gone already");

    let mut zero = MemorySettings::on();
    zero.max_chars = 0;
    assert!(host.set_memory_settings(&zero).is_err());
    assert!(
        Host::open(host.data_dir()).unwrap().memories().await.is_ok(),
        "the sessions database keeps memory by default"
    );
}

const KEPT: &str =
    r#"{"memories":[{"content":"Prefers trains over planes","kind":"preference","origin":"stated","action":"new"}]}"#;

#[tokio::test]
async fn remember_keeps_what_the_extractor_finds_and_only_when_memory_is_on() {
    let dir = tempfile::tempdir().unwrap();
    let host = Host::open(dir.path().join("data"))
        .unwrap()
        .with_memory_store(remembered());
    let mut session: Option<SessionId> = None;
    for text in ["one", "two", "three"] {
        let (_m, client) = scripted(vec![Turn::text("ok")]);
        let mut request = TurnRequest::new(text).with_model(client);
        if let Some(id) = &session {
            request = request.in_session(id.clone());
        }
        let mut handle = host.start_turn(request).await.unwrap();
        session = Some(handle.session.clone());
        drain(&mut handle).await;
    }
    let session = session.unwrap();
    let (_m, extractor) = scripted(vec![Turn::text(KEPT)]);
    let mut turned_off = MemorySettings::on();
    turned_off.enabled = false;
    host.set_memory_settings(&turned_off).unwrap();
    let off = host.remember(&session, Arc::clone(&extractor)).await.unwrap_err();
    assert!(off.message().contains("memory is off"), "{}", off.message());

    host.set_memory_settings(&MemorySettings::on()).unwrap();
    let kept = host.remember(&session, extractor).await.unwrap();
    assert_eq!(kept, ["Prefers trains over planes"]);
    let memory = host.memories().await.unwrap().remove(0);
    assert_eq!(
        (memory.origin, memory.session),
        (Origin::Stated, Some(session.as_str().to_owned())),
        "as the model read it, from that conversation"
    );
}

#[tokio::test]
async fn with_auto_extract_the_turn_ends_first_and_what_was_kept_is_told_after() {
    let dir = tempfile::tempdir().unwrap();
    let host = Host::open(dir.path().join("data"))
        .unwrap()
        .with_memory_store(remembered());
    host.set_memory_settings(&MemorySettings {
        auto_extract: true,
        ..MemorySettings::on()
    })
    .unwrap();
    let mut session: Option<SessionId> = None;
    let mut last = Vec::new();
    for (n, text) in ["one", "two", "three"].into_iter().enumerate() {
        // The third turn's model also answers the extraction call that follows it.
        let turns = if n == 2 {
            vec![Turn::text("ok"), Turn::text(KEPT)]
        } else {
            vec![Turn::text("ok")]
        };
        let (_m, client) = scripted(turns);
        let mut request = TurnRequest::new(text).with_model(client);
        if let Some(id) = &session {
            request = request.in_session(id.clone());
        }
        let mut handle = host.start_turn(request).await.unwrap();
        session = Some(handle.session.clone());
        last = drain(&mut handle).await;
    }
    let finished = last
        .iter()
        .position(|e| matches!(e, TurnEvent::Finished { .. }))
        .unwrap();
    let kept = last
        .iter()
        .position(|e| matches!(e, TurnEvent::MemoryKept { names } if names == &["Prefers trains over planes"]))
        .unwrap_or_else(|| panic!("{last:?}"));
    assert!(kept > finished, "memory is kept after the turn has ended");
    assert_eq!(host.memories().await.unwrap().len(), 1);
}

/// The memory block of a turn's system prompt, from its header to the end.
fn memory_block(request: &ModelRequest) -> String {
    let system = request.system.clone().unwrap_or_default();
    system
        .find("## Memory from earlier sessions")
        .map(|start| system[start..].to_owned())
        .unwrap_or_default()
}

#[tokio::test]
async fn a_project_memory_is_read_in_its_conversations_and_a_given_memory_stays() {
    let dir = tempfile::tempdir().unwrap();
    let store = remembered();
    let host = Host::open(dir.path().join("data"))
        .unwrap()
        .with_memory_store(Arc::clone(&store) as Arc<dyn Memories>);
    host.set_memory_settings(&MemorySettings::on()).unwrap();
    let project_dir = dir.path().join("shop");
    std::fs::create_dir_all(&project_dir).unwrap();
    let project = host.projects().add("Shop", &project_dir).unwrap();
    let local = || Scope::User("local".into());
    for (scope, kind, content) in [
        (local(), "fact", "The garden has tomatoes."),
        (local(), "fact", "The build uses cargo."),
        (
            Scope::Project(project.id.clone()),
            "decision",
            "Deploys of the shop go through staging.",
        ),
    ] {
        store
            .add(NewMemory::new(scope, Category::Semantic, kind, content, Origin::Stated))
            .await
            .unwrap();
    }

    let outside = first_request(&host, TurnRequest::new("how do deploys work")).await;
    assert!(
        !memory_block(&outside).contains("staging"),
        "a project's memory stays in it"
    );
    let inside = first_request(
        &host,
        TurnRequest::new("how do deploys work").in_project(project.id.clone()),
    )
    .await;
    assert!(
        memory_block(&inside).contains("- Deploys of the shop go through staging. (project)"),
        "{}",
        memory_block(&inside)
    );

    // Two turns of one conversation: what the first was given opens the second's block.
    let (first_model, client) = scripted(vec![Turn::text("ok")]);
    let mut handle = host
        .start_turn(TurnRequest::new("what grows in the garden").with_model(client))
        .await
        .unwrap();
    let session = handle.session.clone();
    drain(&mut handle).await;
    let first = memory_block(&first_model.requests()[0]);
    assert!(first.contains("tomatoes"), "{first}");
    let (second_model, client) = scripted(vec![Turn::text("ok")]);
    drain(
        &mut host
            .start_turn(
                TurnRequest::new("and the cargo build")
                    .with_model(client)
                    .in_session(session),
            )
            .await
            .unwrap(),
    )
    .await;
    let second = memory_block(&second_model.requests()[0]);
    assert!(second.starts_with(&first), "{first}\n---\n{second}");
    assert!(second.contains("The build uses cargo."), "{second}");
}

/// A host learning after each turn with `conflicts`, a memory the person stated, and a conversation of three turns
/// whose extraction proposes an inferred memory that would replace it.
async fn after_a_contradiction(
    conflicts: ConflictMode,
) -> (tempfile::TempDir, Host, SessionId, seshat_agent_memory::Memory) {
    let dir = tempfile::tempdir().unwrap();
    let store = remembered();
    let stated = store
        .add(NewMemory::new(
            Scope::User("local".into()),
            Category::Semantic,
            "preference",
            "Prefers long, detailed answers.",
            Origin::Stated,
        ))
        .await
        .unwrap();
    let host = Host::open(dir.path().join("data"))
        .unwrap()
        .with_memory_store(Arc::clone(&store) as Arc<dyn Memories>);
    let mut settings = MemorySettings::on();
    settings.auto_extract = true;
    settings.conflicts = conflicts;
    host.set_memory_settings(&settings).unwrap();
    let guess = json!({"memories": [{
        "content": "Prefers short answers.", "kind": "preference", "origin": "inferred",
        "action": "update", "target": stated.id.0
    }]});
    let mut session: Option<SessionId> = None;
    for (n, text) in ["one", "two", "three"].into_iter().enumerate() {
        let turns = if n == 2 {
            vec![Turn::text("ok"), Turn::text(guess.to_string())]
        } else {
            vec![Turn::text("ok")]
        };
        let (_m, client) = scripted(turns);
        let mut request = TurnRequest::new(text).with_model(client);
        if let Some(id) = &session {
            request = request.in_session(id.clone());
        }
        let mut handle = host.start_turn(request).await.unwrap();
        session = Some(handle.session.clone());
        drain(&mut handle).await;
    }
    (dir, host, session.unwrap(), stated)
}

#[tokio::test]
async fn a_memory_to_confirm_is_asked_about_after_the_turn() {
    let (_dir, host, session, stated) = after_a_contradiction(ConflictMode::Ask).await;
    let requests = host.memory_requests(&session, Duration::from_secs(10)).await.unwrap();
    assert!(requests.replaced.is_empty());
    assert_eq!(requests.to_confirm.len(), 1);
    let change = &requests.to_confirm[0];
    assert_eq!(change.new.content, "Prefers short answers.");
    assert_eq!(
        change.old.as_ref().map(|old| old.id),
        Some(stated.id),
        "the old one beside it"
    );
    assert_eq!(host.pending_memories().await.unwrap().len(), 1, "on the page too");

    assert!(host.resolve_memory(change.new.id, true).await.unwrap());
    assert!(host.pending_memories().await.unwrap().is_empty());
    assert!(
        host.memory_requests(&session, Duration::ZERO)
            .await
            .unwrap()
            .to_confirm
            .is_empty(),
        "settled: nothing more to ask"
    );
    let kept: Vec<String> = host
        .memories()
        .await
        .unwrap()
        .into_iter()
        .filter(|memory| memory.status == seshat_agent_memory::Status::Active)
        .map(|memory| memory.content)
        .collect();
    assert_eq!(kept, ["Prefers short answers."]);
}

#[tokio::test]
async fn in_auto_mode_the_new_memory_replaces_the_old_and_says_so() {
    let (_dir, host, session, stated) = after_a_contradiction(ConflictMode::Auto).await;
    let requests = host.memory_requests(&session, Duration::from_secs(10)).await.unwrap();
    assert!(requests.to_confirm.is_empty());
    assert_eq!(requests.replaced.len(), 1);
    let old = requests.replaced[0].old.as_ref().unwrap();
    assert_eq!(
        (old.id, old.status),
        (stated.id, seshat_agent_memory::Status::Superseded)
    );
    assert!(host.pending_memories().await.unwrap().is_empty());
}

#[tokio::test]
async fn in_later_mode_the_memory_waits_on_the_page() {
    let (_dir, host, session, _stated) = after_a_contradiction(ConflictMode::Later).await;
    let requests = host.memory_requests(&session, Duration::from_secs(10)).await.unwrap();
    assert!(
        requests.to_confirm.is_empty() && requests.replaced.is_empty(),
        "nothing asked"
    );
    let pending = host.pending_memories().await.unwrap();
    assert_eq!(pending.len(), 1);
    assert!(
        host.resolve_memory(pending[0].new.id, false).await.unwrap(),
        "kept the old one"
    );
    assert!(host.pending_memories().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_project_learns_from_its_conversations_and_keeps_it_to_itself() {
    let dir = tempfile::tempdir().unwrap();
    let store = remembered();
    let host = Host::open(dir.path().join("data"))
        .unwrap()
        .with_memory_store(Arc::clone(&store) as Arc<dyn Memories>);
    let mut settings = MemorySettings::on();
    settings.auto_extract = true;
    host.set_memory_settings(&settings).unwrap();
    let (shop_dir, blog_dir) = (dir.path().join("shop"), dir.path().join("blog"));
    std::fs::create_dir_all(&shop_dir).unwrap();
    std::fs::create_dir_all(&blog_dir).unwrap();
    let shop = host.projects().add("Shop", &shop_dir).unwrap();
    let blog = host.projects().add("Blog", &blog_dir).unwrap();
    let learned = json!({"memories": [
        {"content": "The shop deploys to Fly.io from the main branch.", "kind": "procedure", "origin": "stated", "about": "project", "action": "new"},
        {"content": "Prefers short commit messages.", "kind": "preference", "origin": "stated", "about": "user", "action": "new"}
    ]});
    let mut session: Option<SessionId> = None;
    for (n, text) in ["one", "two", "three"].into_iter().enumerate() {
        let turns = if n == 2 {
            vec![Turn::text("ok"), Turn::text(learned.to_string())]
        } else {
            vec![Turn::text("ok")]
        };
        let (_m, client) = scripted(turns);
        let mut request = TurnRequest::new(text).with_model(client).in_project(shop.id.clone());
        if let Some(id) = &session {
            request = request.in_session(id.clone());
        }
        let mut handle = host.start_turn(request).await.unwrap();
        session = Some(handle.session.clone());
        drain(&mut handle).await;
    }
    let shop_scope = Scope::Project(shop.id.clone());
    let all = host.memories().await.unwrap();
    let deploy = all
        .iter()
        .find(|memory| memory.content.starts_with("The shop deploys"))
        .unwrap();
    assert_eq!(deploy.scope, shop_scope, "about the project: in the project");
    let commits = all
        .iter()
        .find(|memory| memory.content.starts_with("Prefers short"))
        .unwrap();
    assert_eq!(commits.scope, Scope::User("local".into()), "about the person: theirs");

    // The next conversation of the project recalls it; another project's does not.
    let in_shop = first_request(
        &host,
        TurnRequest::new("how do we deploy the shop?").in_project(shop.id.clone()),
    )
    .await;
    assert!(
        memory_block(&in_shop).contains("Fly.io from the main branch. (project)"),
        "{}",
        memory_block(&in_shop)
    );
    let in_blog = first_request(
        &host,
        TurnRequest::new("how do we deploy the shop?").in_project(blog.id.clone()),
    )
    .await;
    assert!(!memory_block(&in_blog).contains("Fly.io"), "{}", memory_block(&in_blog));

    // The manager acts on a project's memory in its own scope.
    let edited = host
        .edit_memory(deploy.id, "The shop deploys to Fly.io from the release branch.")
        .await
        .unwrap();
    assert_eq!(edited.scope, shop_scope);
    assert_eq!(host.memory_history(edited.id).await.unwrap().len(), 2);
    assert!(host.retire_memory(edited.id).await.unwrap());
    assert!(host.forget_memory(edited.id).await.unwrap());
    assert!(
        host.forget_all_memories().await.unwrap() >= 2,
        "the person's and the projects'"
    );
    assert!(host.memories().await.unwrap().is_empty());
}

// ---- sandbox ----

#[tokio::test]
async fn a_sandbox_that_was_asked_for_and_is_not_running_refuses_the_turn() {
    let dir = tempfile::tempdir().unwrap();
    let host = Host::open(dir.path().join("data")).unwrap();
    if !seshat_host::sandbox_supported() {
        // No backend on this platform: the setting is refused rather than left on to refuse every turn.
        let mut wanted = SandboxSettings::default();
        wanted.enabled = true;
        assert!(host.set_sandbox_settings(&wanted).is_err(), "no backend to turn on");
        assert!(!host.sandbox_apply().await.unwrap().running);
        let request = first_request(&host, TurnRequest::new("hello")).await;
        assert!(!names(&request).is_empty(), "turns work without a sandbox backend");
        return;
    }
    assert_eq!(host.sandbox_settings().unwrap(), SandboxSettings::default());
    let status = host.sandbox_apply().await.unwrap();
    assert!(!status.running, "off by default");

    let mut wanted = SandboxSettings::default();
    wanted.enabled = true;
    assert!(
        host.set_sandbox_settings(&wanted).is_err(),
        "a sandbox needs its program"
    );
    wanted.program = Some(dir.path().join("definitely-not-a-sandbox"));
    wanted.deny_read = vec![dir.path().join("secrets")];
    host.set_sandbox_settings(&wanted).unwrap();
    assert_eq!(host.sandbox_settings().unwrap(), wanted, "kept");

    assert!(host.sandbox_apply().await.is_err(), "it cannot start");
    let (_m, client) = scripted(vec![Turn::text("hi")]);
    let refused = host
        .start_turn(TurnRequest::new("run something").with_model(client))
        .await
        .unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::Denied);
    assert!(refused.message().contains("sandbox"), "{}", refused.message());

    wanted.enabled = false;
    host.set_sandbox_settings(&wanted).unwrap();
    assert!(!host.sandbox_apply().await.unwrap().running);
    let request = first_request(&host, TurnRequest::new("hello")).await;
    assert!(!names(&request).is_empty(), "turns work again once the sandbox is off");
}

#[test]
fn an_app_prepares_the_sandbox_and_keeps_the_identity_where_supported() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let host = Host::open(&data).unwrap();
    let program = dir.path().join("seshat-sandboxd.exe");
    let defaults = seshat_host::default_deny_read(Some(Path::new("C:/Users/me")), None, None, &data);
    assert!(defaults.iter().any(|p| p.ends_with(".ssh")), "{defaults:?}");
    assert!(
        defaults.contains(&data.join("sessions.db")),
        "the app's own files, one by one"
    );
    assert!(
        !defaults.contains(&data),
        "never the data folder itself: the workspaces live in it"
    );

    let first = host.sandbox_prepare(program.clone(), defaults.clone()).unwrap();
    if !seshat_host::sandbox_supported() {
        assert!(!first.enabled, "no backend on this platform");
        assert_eq!(first.program.as_deref(), Some(program.as_path()));
        return;
    }
    assert!(first.enabled, "on until the person chooses");
    assert!(first.allow_network, "the app's commands have the network");
    assert_eq!(first.program.as_deref(), Some(program.as_path()));
    assert_eq!(first.deny_read, defaults);
    if cfg!(windows) {
        let sid = first.capability_sid.clone().unwrap();
        assert!(sid.starts_with("S-1-5-21-") && sid.split('-').count() == 8, "{sid}");
    }
    let again = host.sandbox_prepare(program.clone(), defaults.clone()).unwrap();
    assert_eq!(
        again.capability_sid, first.capability_sid,
        "made once: taking a refusal back needs it"
    );

    // The person turns it off and changes the list: the app keeps their choices.
    let mut chosen = again.clone();
    chosen.enabled = false;
    chosen.decided = true;
    chosen.deny_read = vec![dir.path().join("mine")];
    chosen.deny_read_set = true;
    // What an earlier version stored, which no one chose.
    chosen.allow_network = false;
    host.set_sandbox_settings(&chosen).unwrap();
    let kept = host.sandbox_prepare(program, defaults).unwrap();
    assert!(!kept.enabled);
    assert!(kept.allow_network);
    assert!(host.sandbox_settings().unwrap().allow_network, "saved");
    assert_eq!(kept.deny_read, vec![dir.path().join("mine")]);
}

#[tokio::test]
async fn an_old_settings_file_does_not_turn_on_an_unsupported_sandbox() {
    if seshat_host::sandbox_supported() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let program = dir.path().join("seshat-sandboxd");
    std::fs::write(&program, b"").unwrap();
    let host = Host::open(&data).unwrap();
    let old = json!({"version": 1, "values": {"sandbox": {
        "enabled": true,
        "program": program,
    }}});
    std::fs::write(data.join("settings.json"), serde_json::to_vec(&old).unwrap()).unwrap();

    let settings = host.sandbox_settings().unwrap();
    assert!(!settings.enabled, "a file from before the gate cannot turn it on");
    assert_eq!(settings.program.as_deref(), Some(program.as_path()));
    assert!(
        !host.sandbox_apply().await.unwrap().running,
        "the host shells stay in use"
    );
}

/// The calls of the sandbox's test, in order: read a protected file, write outside, work inside, then git in the
/// workspace (a repository, its status, an identity, a commit whose message has a line like an option).
fn sandboxed_calls(secrets: &str, outside: &str) -> Vec<Turn> {
    vec![
        Turn::tool_call("c1", "bash", json!({"command": format!("cat '{secrets}/key.txt'")})),
        Turn::tool_call(
            "c2",
            "bash",
            json!({"command": format!("echo x > '{outside}/out.txt'")}),
        ),
        Turn::tool_call(
            "c3",
            "bash",
            json!({"command": "echo inside > inside.txt && cat inside.txt"}),
        ),
        Turn::tool_call("c4", "bash", json!({"command": "git init -q"})),
        Turn::tool_call("c5", "tool_search", json!({"query": "git status"})),
        Turn::tool_call("c6", "git_status", json!({})),
        Turn::tool_call(
            "c7",
            "bash",
            json!({"command": "git config user.name Ana && git config user.email ana@example.com && git config commit.gpgsign false"}),
        ),
        Turn::tool_call(
            "c8",
            "git_commit",
            json!({"message": "Add inside\n\n--amend stays text", "paths": ["inside.txt"]}),
        ),
        Turn::text("done"),
    ]
}

/// With `SESHAT_SANDBOXD` naming the sidecar (Windows): the sandbox an app prepares protects its list and starts, and
/// the agent's commands run in it: a protected file cannot be read, nothing is written outside the workspace, the
/// workspace itself works, the git tools too (14.10f1); turned off, the protection is taken back.
#[tokio::test]
async fn the_sandbox_an_app_prepares_confines_the_agents_commands() {
    let Some(program) = std::env::var_os("SESHAT_SANDBOXD").filter(|_| cfg!(windows)) else {
        eprintln!("skipped: set SESHAT_SANDBOXD to the seshat-sandboxd binary to run it (Windows)");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let host = Arc::new(Host::open(dir.path().join("data")).unwrap());
    let secrets = dir.path().join("secrets");
    std::fs::create_dir_all(&secrets).unwrap();
    std::fs::write(secrets.join("key.txt"), "do-not-read").unwrap();
    let outside = tempfile::tempdir().unwrap();
    let slash = |path: &Path| path.display().to_string().replace('\\', "/");

    let settings = host.sandbox_prepare(program.into(), vec![secrets.clone()]).unwrap();
    // Started in the background, as an app does at launch: the turn sent at once waits for it instead of being refused.
    let start = tokio::spawn(host.sandbox_start(SandboxSettings::default(), settings.clone()));

    let (model, client) = scripted(sandboxed_calls(&slash(&secrets), &slash(outside.path())));
    drain(
        &mut host
            .start_turn(
                TurnRequest::new("try")
                    .with_model(client)
                    .with_mode(PermissionMode::Autonomous),
            )
            .await
            .unwrap(),
    )
    .await;
    assert!(start.await.unwrap().unwrap().running);
    // The calls' results, in order, as the model read them.
    let results: Vec<String> = model
        .requests()
        .last()
        .unwrap()
        .messages
        .iter()
        .flat_map(|message| {
            message
                .tool_results()
                .map(|result| format!("{:?}", result.content))
                .collect::<Vec<_>>()
        })
        .collect();
    assert_eq!(results.len(), 8, "{results:?}");
    assert!(
        results[0].contains("Permission denied") && !results[0].contains("do-not-read"),
        "{}",
        results[0]
    );
    assert!(results[1].contains("Permission denied"), "{}", results[1]);
    assert!(
        !outside.path().join("out.txt").exists(),
        "written outside the workspace"
    );
    assert!(
        results[2].contains("exit code 0") && results[2].contains("inside"),
        "{}",
        results[2]
    );
    // git runs in the sandbox, through the git tools: the new repository's status, `inside.txt` untracked.
    assert!(
        results[5].contains("clean") && results[5].contains("inside.txt") && !results[5].contains("git failed"),
        "{}",
        results[5]
    );
    // A commit in the sandbox, which passes nothing to a command's standard input: the message goes as an argument.
    assert!(
        results[7].contains("hash") && results[7].contains("1 file changed") && !results[7].contains("git failed"),
        "{}",
        results[7]
    );

    // Turned off: the refusal is taken back, the file is readable again on the machine.
    let mut off = settings.clone();
    off.enabled = false;
    off.decided = true;
    host.set_sandbox_settings(&off).unwrap();
    host.sandbox_protect(&settings, &off).await.unwrap();
    assert!(!host.sandbox_apply().await.unwrap().running);
    assert_eq!(std::fs::read_to_string(secrets.join("key.txt")).unwrap(), "do-not-read");
}

// ---- hooks ----

#[test]
fn hooks_are_checked_and_kept_in_order() {
    let dir = tempfile::tempdir().unwrap();
    let host = Host::open(dir.path().join("data")).unwrap();
    let hooks = host.hooks();
    assert!(hooks.upsert(PreToolHook::new("../x", "X", "exit 0")).is_err());
    assert!(hooks.upsert(PreToolHook::new("a", "A", "  ")).is_err());
    let mut slow = PreToolHook::new("a", "A", "exit 0");
    slow.timeout_secs = Some(301);
    assert!(hooks.upsert(slow).is_err());
    hooks.upsert(PreToolHook::new("a", "", "exit 0")).unwrap();
    hooks.upsert(PreToolHook::new("b", "B", "exit 0")).unwrap();
    hooks.upsert(PreToolHook::new("a", "Guard", "exit 1")).unwrap();
    let list = hooks.list().unwrap();
    assert_eq!(list.iter().map(|h| h.name.as_str()).collect::<Vec<_>>(), ["Guard", "B"]);
    assert_eq!(list[0].matcher, "*");
    assert!(hooks.remove("b").unwrap() && !hooks.remove("b").unwrap());
}

/// A turn in auto mode where the model calls `write_note`; returns what the tool did and the events.
async fn call_write(host: &Host, ran: &Arc<AtomicUsize>) -> (usize, Vec<TurnEvent>) {
    let before = ran.load(Ordering::SeqCst);
    let (_m, client) = scripted(vec![
        Turn::tool_call("c1", "write_note", json!({"note": "x"})),
        Turn::text("done"),
    ]);
    let mut handle = host
        .start_turn(
            TurnRequest::new("write it")
                .with_mode(PermissionMode::Autonomous)
                .with_model(client),
        )
        .await
        .unwrap();
    let events = drain(&mut handle).await;
    (ran.load(Ordering::SeqCst) - before, events)
}

#[tokio::test]
async fn a_hook_that_exits_non_zero_stops_the_call_and_one_that_exits_zero_lets_it_through() {
    let dir = tempfile::tempdir().unwrap();
    let ran = Arc::new(AtomicUsize::new(0));
    let host = Host::open(dir.path().join("data"))
        .unwrap()
        .with_tools(writer_factory(&ran));

    let (runs, _) = call_write(&host, &ran).await;
    assert_eq!(runs, 1, "no hook: the call runs");

    let mut guard = PreToolHook::new("guard", "No notes", "exit 3");
    guard.matcher = "write_*".into();
    host.hooks().upsert(guard.clone()).unwrap();
    let (runs, events) = call_write(&host, &ran).await;
    assert_eq!(runs, 0, "blocked");
    assert!(
        events
            .iter()
            .any(|e| matches!(e, TurnEvent::ToolResult { is_error: true, text, .. } if text.contains("No notes"))),
        "the model is told which hook refused: {events:?}"
    );

    guard.matcher = "other_*".into();
    host.hooks().upsert(guard.clone()).unwrap();
    assert_eq!(
        call_write(&host, &ran).await.0,
        1,
        "a hook for other tools does not touch this one"
    );

    guard.matcher = "*".into();
    guard.command = "exit 0".into();
    host.hooks().upsert(guard.clone()).unwrap();
    assert_eq!(call_write(&host, &ran).await.0, 1, "exit 0 lets it through");

    guard.enabled = false;
    guard.command = "exit 1".into();
    host.hooks().upsert(guard).unwrap();
    assert_eq!(call_write(&host, &ran).await.0, 1, "a disabled hook does not run");
}

#[tokio::test]
async fn the_hook_reads_the_call_on_its_standard_input_and_a_slow_one_blocks() {
    let dir = tempfile::tempdir().unwrap();
    let ran = Arc::new(AtomicUsize::new(0));
    let host = Host::open(dir.path().join("data"))
        .unwrap()
        .with_tools(writer_factory(&ran));

    // `grep` finds the tool name in the JSON it is given (a POSIX shell, as the shell tool uses).
    host.hooks()
        .upsert(PreToolHook::new("sees", "Sees the call", "grep -q write_note"))
        .unwrap();
    assert_eq!(call_write(&host, &ran).await.0, 1, "the call was on its standard input");

    let mut slow = PreToolHook::new("slow", "Slow guard", "sleep 5");
    slow.timeout_secs = Some(1);
    host.hooks().upsert(slow).unwrap();
    let (runs, events) = call_write(&host, &ran).await;
    assert_eq!(runs, 0, "a guard that does not answer in time blocks");
    assert!(
        events
            .iter()
            .any(|e| matches!(e, TurnEvent::ToolResult { text, .. } if text.contains("timed out"))),
        "{events:?}"
    );
}

/// With `SESHAT_SANDBOXD` naming the sidecar: a project's folder is looked at, a ready one is repaired without asking
/// and nothing is recorded, and a folder never repaired is not undone. A folder that needs a repair is not repaired
/// here: that opens the administrator prompt.
#[tokio::test]
async fn a_projects_folder_is_looked_at_and_only_a_repaired_one_is_undone() {
    let Some(program) = std::env::var_os("SESHAT_SANDBOXD") else {
        eprintln!("skipped: set SESHAT_SANDBOXD to the seshat-sandboxd binary to run it");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("project");
    std::fs::create_dir(&folder).unwrap();
    let host = Host::open(dir.path().join("data")).unwrap();
    let id = host.projects().add("project", &folder).unwrap().id;

    // The sandbox off: nothing to say.
    assert_eq!(host.sandbox_folder(&id).await.unwrap(), None);
    assert!(host.sandbox_repair(&id).await.is_err());

    let mut settings = host.sandbox_settings().unwrap();
    settings.program = Some(program.into());
    settings.enabled = seshat_host::sandbox_supported();
    if !settings.enabled {
        return;
    }
    host.set_sandbox_settings(&settings).unwrap();
    let looked = host.sandbox_folder(&id).await.unwrap().unwrap();
    assert_eq!(looked.state, FolderState::Ready, "{}", looked.reason);
    assert!(!looked.repaired);
    assert!(matches!(
        host.sandbox_repair(&id).await.unwrap(),
        FolderRepair::Repaired(folder) if folder.state == FolderState::Ready && !folder.repaired
    ));
    assert!(host.sandbox_settings().unwrap().repaired.is_empty());
    let undone = host.sandbox_unrepair(&id).await.unwrap_err();
    assert!(undone.message().contains("not repaired here"), "{}", undone.message());
    assert!(host.sandbox_folder("none").await.is_err());
}
