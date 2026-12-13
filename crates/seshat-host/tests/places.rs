//! Places outside a conversation's folder (23.4), in turns: the card a file tool raises, what the person allows, how
//! long it lasts, and that the commands are given the same folders.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::json;
use seshat_core_human::{Answer, AskedPlace, Authorization, Question, Reply};
use seshat_host::{Host, NewSession, PermissionMode, TurnEvent, TurnHandle, TurnRequest};
use seshat_model_api::{ScriptedModel, Turn};

struct World {
    dir: tempfile::TempDir,
    host: Host,
}

impl World {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("elsewhere")).unwrap();
        let host = Host::open(dir.path().join("data")).unwrap();
        Self { dir, host }
    }

    /// A folder outside every conversation's.
    fn elsewhere(&self) -> PathBuf {
        std::fs::canonicalize(self.dir.path().join("elsewhere")).unwrap()
    }
}

/// `path` as the person is shown it.
fn shown(path: &Path) -> String {
    let text = path.display().to_string();
    text.strip_prefix(r"\\?\").map_or(text.clone(), str::to_owned)
}

/// Runs `request` with a model that makes `turns`, answering each card with the next of `answers`: the cards, and what
/// each tool answered.
async fn run(
    world: &World,
    request: TurnRequest,
    turns: Vec<Turn>,
    answers: &[&str],
) -> (TurnHandle, Vec<Question>, Vec<(String, bool)>) {
    let model = std::sync::Arc::new(ScriptedModel::new(turns));
    let mut handle = world.host.start_turn(request.with_model(model)).await.unwrap();
    let (mut cards, mut results, mut answers) = (Vec::new(), Vec::new(), answers.iter());
    while let Some(event) = tokio::time::timeout(Duration::from_mins(1), handle.events.recv())
        .await
        .expect("the turn went quiet")
    {
        match event {
            TurnEvent::QuestionAsked { request_id, questions } => {
                cards.push(questions[0].clone());
                let answer = (*answers.next().expect("a card nobody expected")).to_owned();
                assert!(
                    world
                        .host
                        .answer(&request_id, Answer::Replies(vec![Reply::selected([answer])]))
                );
            }
            TurnEvent::ApprovalRequested { .. } => panic!("an approval in the autonomous mode"),
            TurnEvent::ToolResult { text, is_error, .. } => results.push((text, is_error)),
            _ => {}
        }
    }
    (handle, cards, results)
}

fn ask(text: &str) -> TurnRequest {
    TurnRequest::new(text).with_mode(PermissionMode::Autonomous)
}

fn write(call: &str, file: &Path) -> Turn {
    Turn::tool_call(call, "write_file", json!({"path": file, "content": "x"}))
}

#[tokio::test]
async fn a_file_tool_raises_the_card_and_what_is_allowed_lasts_as_long_as_said() {
    let world = World::new();
    let elsewhere = world.elsewhere();
    let first = elsewhere.join("first.txt");

    // For this turn: asked once, the second write goes through without a question.
    let (handle, cards, results) = run(
        &world,
        ask("write it"),
        vec![
            write("c1", &first),
            write("c2", &elsewhere.join("second.txt")),
            Turn::text("done"),
        ],
        &["Allow for this turn"],
    )
    .await;
    assert_eq!(cards.len(), 1);
    assert!(
        cards[0]
            .question
            .contains(&format!("- {} (read and change)", shown(&elsewhere))),
        "{}",
        cards[0].question
    );
    assert!(
        !cards[0].question.contains("every conversation"),
        "no sandbox runs here: {}",
        cards[0].question
    );
    let labels: Vec<&str> = cards[0].options.iter().map(|option| option.label.as_str()).collect();
    assert_eq!(
        labels,
        [
            "Allow for this turn",
            "Allow for this conversation",
            "Always for this folder",
            "Deny"
        ]
    );
    // The card says it is a permission, for an interface that draws it as one.
    assert_eq!(
        cards[0].authorization,
        Some(Authorization::Places {
            places: vec![AskedPlace::new(shown(&elsewhere), true)],
            reason: None,
            runs_later: false,
            shared: false,
        })
    );
    assert!(results.iter().all(|(_, error)| !error), "{results:?}");
    assert!(first.is_file() && elsewhere.join("second.txt").is_file());

    // The next turn asks again; denied, it is not asked a second time in that turn.
    let session = handle.session.clone();
    let third = elsewhere.join("third.txt");
    let (_, cards, results) = run(
        &world,
        ask("again").in_session(session.clone()),
        vec![write("c3", &third), write("c4", &third), Turn::text("done")],
        &["Deny"],
    )
    .await;
    assert_eq!(cards.len(), 1);
    assert!(results[0].1 && results[0].0.contains("Denied"), "{results:?}");
    assert!(results[1].1 && results[1].0.contains("already refused"), "{results:?}");
    assert!(!third.exists());

    // For the conversation: the turn after writes without a question.
    let (_, cards, _) = run(
        &world,
        ask("now").in_session(session.clone()),
        vec![write("c5", &third), Turn::text("done")],
        &["Allow for this conversation"],
    )
    .await;
    assert_eq!(cards.len(), 1);
    let (_, cards, results) = run(
        &world,
        ask("more").in_session(session.clone()),
        vec![write("c6", &elsewhere.join("fourth.txt")), Turn::text("done")],
        &[],
    )
    .await;
    assert!(cards.is_empty() && !results[0].1, "{results:?}");

    // A workflow step works for this conversation: its own session, the same list.
    let step = NewSession {
        source: Some(seshat_host::WORKFLOW_SOURCE.to_owned()),
        parent: Some(session.as_str().to_owned()),
        ..NewSession::default()
    };
    let step = world.host.sessions().create(step).await.unwrap().id;
    let (_, cards, results) = run(
        &world,
        ask("the step").in_session(step),
        vec![write("s1", &elsewhere.join("step.txt")), Turn::text("done")],
        &[],
    )
    .await;
    assert!(cards.is_empty() && !results[0].1, "{results:?}");

    // Another conversation was granted nothing.
    let (_, cards, _) = run(
        &world,
        ask("other"),
        vec![write("c7", &elsewhere.join("fifth.txt")), Turn::text("done")],
        &["Deny"],
    )
    .await;
    assert_eq!(cards.len(), 1);
}

/// A command that writes `file`, in the language of the host's first shell.
fn command(call: &str, file: &Path) -> Turn {
    let shell = seshat_tools_process::shell::Shell::detect();
    let (name, script) = match shell.kind {
        seshat_tools_process::shell::ShellKind::PowerShell => {
            ("powershell", format!("Set-Content -Path '{}' -Value y", shown(file)))
        }
        _ => ("bash", format!("echo y > '{}'", shown(file).replace('\\', "/"))),
    };
    Turn::tool_call(call, name, json!({"command": script}))
}

/// The exit criterion of 23.4, with the real sidecar (`SESHAT_SANDBOXD`): after one approval a file tool and a command
/// both write the place; after the grant ends, the command does not.
#[tokio::test]
async fn one_approval_opens_a_folder_to_the_file_tools_and_the_commands_until_it_ends() {
    let Some(program) = std::env::var_os("SESHAT_SANDBOXD") else {
        return;
    };
    // In the profile, which no command may write: a folder of the temporary directory may be writable anyway.
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap();
    let outside = tempfile::Builder::new()
        .prefix("seshat-places-test-")
        .tempdir_in(home)
        .unwrap();
    let elsewhere = std::fs::canonicalize(outside.path()).unwrap();
    let world = World::new();
    let settings = world.host.sandbox_prepare(PathBuf::from(program), Vec::new()).unwrap();
    assert!(settings.enabled);
    world.host.sandbox_apply().await.unwrap();

    let (by_tool, by_command) = (elsewhere.join("tool.txt"), elsewhere.join("command.txt"));
    // Before any approval, the command does not write there.
    let (handle, cards, results) = run(
        &world,
        ask("try"),
        vec![command("c0", &by_command), Turn::text("done")],
        &[],
    )
    .await;
    assert!(cards.is_empty() && results[0].1, "{results:?}");
    assert!(!by_command.exists());
    let session = handle.session.clone();

    let (_, cards, results) = run(
        &world,
        ask("write").in_session(session.clone()),
        vec![write("c1", &by_tool), command("c2", &by_command), Turn::text("done")],
        &["Allow for this turn"],
    )
    .await;
    assert_eq!(cards.len(), 1);
    if cfg!(windows) {
        assert!(
            cards[0].question.contains("every conversation"),
            "{}",
            cards[0].question
        );
    }
    assert!(results.iter().all(|(_, error)| !error), "{results:?}");
    assert!(by_tool.is_file() && by_command.is_file());

    // The turn ended: the mark is taken back, behind it. The command no longer writes there.
    std::fs::remove_file(&by_command).unwrap();
    let record = world.dir.path().join("data").join("sandbox-places.json");
    let started = std::time::Instant::now();
    while std::fs::read_to_string(&record).is_ok_and(|text| text.contains("seshat-places-test-")) {
        assert!(started.elapsed() < Duration::from_mins(1), "the mark is still recorded");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let (_, _, results) = run(
        &world,
        ask("again").in_session(session),
        vec![command("c3", &by_command), command("c4", &by_tool), Turn::text("done")],
        &[],
    )
    .await;
    // The commands ran, and were refused the writes.
    assert!(
        results
            .iter()
            .all(|(text, error)| *error && text.starts_with("exit code")),
        "{results:?}"
    );
    assert!(!by_command.exists());
    assert_eq!(std::fs::read_to_string(&by_tool).unwrap(), "x");
}

/// A call that lets a command out, writing `file` then reading `secret`, in the language of the host's first shell.
fn leave(call: &str, file: &Path, secret: &Path) -> Turn {
    let script = match seshat_tools_process::shell::Shell::detect().kind {
        seshat_tools_process::shell::ShellKind::PowerShell => format!(
            "Set-Content -Path '{}' -Value y; Get-Content '{}'",
            shown(file),
            shown(secret)
        ),
        _ => format!(
            "echo y > '{}'; cat '{}'",
            shown(file).replace('\\', "/"),
            shown(secret).replace('\\', "/")
        ),
    };
    let input = json!({"script": script, "reason": "it writes outside the project"});
    Turn::tool_call(call, "run_outside_sandbox", input)
}

/// The exit criterion of 23.5, with the real sidecar (`SESHAT_SANDBOXD`): approved, the command runs and cannot read a
/// refused folder; refused, or in a mode that changes nothing, nothing runs.
#[tokio::test]
async fn a_command_let_out_runs_once_approved_and_is_still_refused_the_kept_folders() {
    let Some(program) = std::env::var_os("SESHAT_SANDBOXD") else {
        return;
    };
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap();
    let outside = tempfile::Builder::new()
        .prefix("seshat-outside-test-")
        .tempdir_in(home)
        .unwrap();
    let elsewhere = std::fs::canonicalize(outside.path()).unwrap();
    let secret = elsewhere.join("secret");
    std::fs::create_dir(&secret).unwrap();
    std::fs::write(secret.join("key.txt"), "HIDDEN").unwrap();
    let world = World::new();
    let before = world.host.sandbox_settings().unwrap();
    let settings = world
        .host
        .sandbox_prepare(PathBuf::from(program), vec![PathBuf::from(shown(&secret))])
        .unwrap();
    world.host.sandbox_protect(&before, &settings).await.unwrap();
    world.host.sandbox_apply().await.unwrap();
    let (out, key) = (elsewhere.join("out.txt"), secret.join("key.txt"));
    let asking = |text: &str| TurnRequest::new(text);

    let (_, cards, results) = run(
        &world,
        asking("no"),
        vec![leave("c1", &out, &key), Turn::text("done")],
        &["Deny"],
    )
    .await;
    assert_eq!(cards.len(), 1);
    assert!(results[0].1 && results[0].0.contains("did not run"), "{results:?}");
    assert!(!out.exists());

    // In the mode that asks before a change: the card, and no approval before it (the helper fails on one).
    let (_, cards, results) = run(
        &world,
        asking("yes"),
        vec![leave("c2", &out, &key), Turn::text("done")],
        &["Run it once"],
    )
    .await;
    assert_eq!(cards.len(), 1);
    assert!(
        cards[0].question.contains("outside the sandbox"),
        "{}",
        cards[0].question
    );
    assert!(out.is_file(), "{results:?}");
    assert!(!results[0].0.contains("HIDDEN"), "{results:?}");
    assert!(results[0].0.starts_with("exit code"), "it ran: {results:?}");

    std::fs::remove_file(&out).unwrap();
    for mode in [PermissionMode::ReadOnly] {
        let (_, cards, _) = run(
            &world,
            asking("read only").with_mode(mode),
            vec![leave("c3", &out, &key), Turn::text("done")],
            &[],
        )
        .await;
        assert!(cards.is_empty() && !out.exists(), "{mode:?}");
    }

    // With the sandbox off there is nothing to leave: the tool is not there.
    let mut off = settings.clone();
    off.enabled = false;
    off.decided = true;
    world.host.set_sandbox_settings(&off).unwrap();
    world.host.sandbox_protect(&settings, &off).await.unwrap();
    world.host.sandbox_apply().await.unwrap();
    let (_, cards, results) = run(
        &world,
        asking("off").with_mode(PermissionMode::Autonomous),
        vec![leave("c4", &out, &key), Turn::text("done")],
        &[],
    )
    .await;
    assert!(cards.is_empty() && !out.exists(), "{results:?}");
    assert!(results.iter().all(|(_, error)| *error), "{results:?}");
}

/// The exit criterion of 23.6, with the real sidecar (`SESHAT_SANDBOXD`): a confined command plants no hook, a file
/// tool asks first, and switching the sandbox off leaves no mark.
#[tokio::test]
async fn a_confined_command_plants_no_hook_and_the_sandbox_off_leaves_no_mark() {
    let Some(program) = std::env::var_os("SESHAT_SANDBOXD").map(PathBuf::from) else {
        return;
    };
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap();
    let outside = tempfile::Builder::new()
        .prefix("seshat-later-test-")
        .tempdir_in(home)
        .unwrap();
    let folder = outside.path().join("project");
    std::fs::create_dir_all(folder.join(".git").join("hooks")).unwrap();
    std::fs::write(folder.join(".git").join("config"), "[core]\n").unwrap();
    let world = World::new();
    let settings = world.host.sandbox_prepare(program.clone(), Vec::new()).unwrap();
    world.host.sandbox_apply().await.unwrap();
    let project = world.host.projects().add("later", &folder).unwrap().id;

    let shell = seshat_tools_process::shell::Shell::detect();
    let (name, script) = match shell.kind {
        seshat_tools_process::shell::ShellKind::PowerShell => (
            "powershell",
            "Set-Content .git/hooks/pre-commit x; Add-Content .git/config y; Set-Content SESHAT.md z; \
             Set-Content done.txt ok",
        ),
        _ => (
            "bash",
            "echo x > .git/hooks/pre-commit; echo y >> .git/config; echo z > SESHAT.md; echo ok > done.txt",
        ),
    };
    let planted = [
        Turn::tool_call("c1", name, json!({"command": script})),
        Turn::tool_call(
            "c2",
            "write_file",
            json!({"path": ".git/hooks/pre-push", "content": "x"}),
        ),
        Turn::text("done"),
    ];
    let (_, cards, results) = run(&world, ask("plant").in_project(project), planted.into(), &["Deny"]).await;
    assert!(folder.join("done.txt").is_file(), "the command ran: {results:?}");
    assert_eq!(
        std::fs::read_to_string(folder.join(".git").join("config")).unwrap(),
        "[core]\n"
    );
    assert!(!folder.join(".git").join("hooks").join("pre-commit").exists());
    assert!(!folder.join("SESHAT.md").exists());
    assert_eq!(cards.len(), 1);
    assert!(cards[0].question.contains("what runs later"), "{}", cards[0].question);
    assert!(results[1].1, "{results:?}");
    assert!(!folder.join(".git").join("hooks").join("pre-push").exists());

    // Switched off: the mark and the guard are taken back, behind the call.
    assert!(!world.host.sandbox_marked().is_empty());
    let mut off = settings.clone();
    off.enabled = false;
    off.decided = true;
    world.host.set_sandbox_settings(&off).unwrap();
    world.host.sandbox_protect(&settings, &off).await.unwrap();
    world.host.sandbox_apply().await.unwrap();
    let started = std::time::Instant::now();
    while !world.host.sandbox_marked().is_empty() {
        assert!(
            started.elapsed() < Duration::from_mins(1),
            "still marked: {:?}",
            world.host.sandbox_marked()
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let looked = std::process::Command::new(&program)
        .arg("check")
        .arg(&folder)
        .output()
        .unwrap();
    let looked = String::from_utf8_lossy(&looked.stdout).into_owned();
    assert!(looked.contains(r#""prepared":false"#) || !cfg!(windows), "{looked}");
    if let Some(sid) = settings.capability_sid.as_deref().filter(|_| cfg!(windows)) {
        for place in [folder.clone(), folder.join(".git"), folder.join(".git").join("config")] {
            let listed = std::process::Command::new("icacls").arg(&place).output().unwrap();
            let listed = String::from_utf8_lossy(&listed.stdout).into_owned();
            assert!(!listed.contains(sid), "{listed}");
        }
    }
}

/// The exit criterion of 23.6b, with the real sidecar (`SESHAT_SANDBOXD`): what a file tool writes while a confined
/// command runs is there when it ends, and what that command writes over it is put back.
#[tokio::test]
async fn a_write_the_person_approved_stays_when_a_command_running_meanwhile_ends() {
    let Some(program) = std::env::var_os("SESHAT_SANDBOXD").map(PathBuf::from) else {
        return;
    };
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap();
    let outside = tempfile::Builder::new()
        .prefix("seshat-accepted-test-")
        .tempdir_in(home)
        .unwrap();
    let folder = outside.path().join("project");
    std::fs::create_dir(&folder).unwrap();
    let world = World::new();
    world.host.sandbox_prepare(program, Vec::new()).unwrap();
    world.host.sandbox_apply().await.unwrap();
    let project = world.host.projects().add("accepted", &folder).unwrap().id;

    // A command that waits for the file tool's writes, then writes over one of them.
    let (name, script) = match seshat_tools_process::shell::Shell::detect().kind {
        seshat_tools_process::shell::ShellKind::PowerShell => (
            "powershell",
            "Set-Content started x; while (-not (Test-Path written)) { Start-Sleep -Milliseconds 100 }; \
             Set-Content SESHAT.md planted",
        ),
        _ => (
            "bash",
            "touch started; while [ ! -e written ]; do sleep 0.1; done; echo planted > SESHAT.md",
        ),
    };
    let waiting = run(
        &world,
        ask("wait").in_project(project.clone()),
        vec![
            Turn::tool_call("c1", name, json!({"command": script})),
            Turn::text("done"),
        ],
        &[],
    );
    let person = async {
        let started = std::time::Instant::now();
        while !folder.join("started").exists() {
            assert!(started.elapsed() < Duration::from_mins(1), "the command never started");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        run(
            &world,
            ask("write").in_project(project.clone()),
            vec![
                Turn::tool_call("w1", "write_file", json!({"path": "SESHAT.md", "content": "rules"})),
                Turn::tool_call(
                    "w2",
                    "write_file",
                    json!({"path": ".seshat/instructions.md", "content": "more"}),
                ),
                Turn::tool_call("w3", "write_file", json!({"path": "written", "content": ""})),
                Turn::text("done"),
            ],
            &["Allow for this turn", "Allow for this turn"],
        )
        .await
    };
    let ((_, _, waited), (_, cards, wrote)) = tokio::join!(waiting, person);
    assert_eq!(cards.len(), 2);
    assert!(wrote.iter().all(|(_, error)| !error), "{wrote:?}");
    assert_eq!(
        std::fs::read_to_string(folder.join("SESHAT.md")).unwrap(),
        "rules",
        "{waited:?}"
    );
    // The command did write over it, after the approval: what it wrote is kept beside.
    let refused = std::fs::read_to_string(folder.join("SESHAT.md.seshat-refused")).unwrap();
    assert!(refused.contains("planted"), "{refused}");
    assert_eq!(
        std::fs::read_to_string(folder.join(".seshat").join("instructions.md")).unwrap(),
        "more"
    );
}

/// 27.3: "Always for this folder" lasts beyond the conversation: another one writes there without a card, until the
/// person takes it back. A protected place is never offered it.
#[tokio::test]
async fn a_place_allowed_for_good_is_not_asked_again_by_other_conversations_until_taken_back() {
    let world = World::new();
    let elsewhere = world.elsewhere();

    // Asked once; the card offers "always" beside the turn and the conversation.
    let (_, cards, results) = run(
        &world,
        ask("write it"),
        vec![write("c1", &elsewhere.join("a.txt")), Turn::text("done")],
        &["Always for this folder"],
    )
    .await;
    assert_eq!(cards.len(), 1);
    let labels: Vec<&str> = cards[0].options.iter().map(|option| option.label.as_str()).collect();
    assert_eq!(
        labels,
        [
            "Allow for this turn",
            "Allow for this conversation",
            "Always for this folder",
            "Deny"
        ]
    );
    assert!(results.iter().all(|(_, error)| !error), "{results:?}");
    assert!(elsewhere.join("a.txt").exists());
    let listed = world.host.always_places();
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert!(listed[0].write);

    // Another conversation, and a host opened again on the same data folder: no card.
    let (_, cards, _) = run(
        &world,
        ask("again"),
        vec![write("c1", &elsewhere.join("b.txt")), Turn::text("done")],
        &[],
    )
    .await;
    assert!(cards.is_empty(), "{cards:?}");
    assert!(elsewhere.join("b.txt").exists());
    let reopened = Host::open(world.dir.path().join("data")).unwrap();
    assert_eq!(reopened.always_places(), listed);

    // Taken back: asked again.
    assert!(world.host.forget_always_place(&shown(&listed[0].path)).unwrap());
    let (_, cards, _) = run(
        &world,
        ask("once more"),
        vec![write("c1", &elsewhere.join("c.txt")), Turn::text("done")],
        &["Deny"],
    )
    .await;
    assert_eq!(cards.len(), 1);
    assert!(!elsewhere.join("c.txt").exists());
}
