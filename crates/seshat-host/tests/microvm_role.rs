#![cfg(feature = "microvm")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::print_stderr)]
//! A role in the bundled `minimal` profile, working in a real micro-VM (31.E10): its shell command runs in the guest, in the
//! project's folder shared at `/workspace`. Skipped unless `SESHAT_MSB` names the program (`SESHAT_MSB_HOME` keeps its
//! state apart); needs the pinned `alpine` image (pulled at the first run) and a machine that can boot a VM.
//!
//! On Windows, run the built test program itself, not `cargo test` (see `seshat-env-microvm`'s `tests/real.rs`).

use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use seshat_core_human::{Answer, Decision};
use seshat_env_api::{EnvBackend as _, ProtectedPlaces};
use seshat_env_microvm::{MicroVmBackend, MicroVmOptions, MsbCli};
use seshat_host::{Host, Role, RoleMode, RolePlace, Team, TurnEvent, TurnRequest};
use seshat_model_api::{ScriptedModel, Turn};

#[tokio::test]
async fn a_role_in_the_minimal_profile_runs_its_commands_in_a_real_micro_vm() {
    let Some(program) = std::env::var_os("SESHAT_MSB") else {
        eprintln!("skipped: SESHAT_MSB is not set");
        return;
    };
    let home = std::env::var_os("SESHAT_MSB_HOME");
    let dir = tempfile::tempdir().unwrap();
    let host = Host::open(dir.path().join("data")).unwrap();
    let mut options = MicroVmOptions::new(format!("host-test-{}", std::process::id()));
    options.program = program.clone();
    options.home.clone_from(&home);
    let mut cli = MsbCli::new(program);
    if let Some(home) = &home {
        cli = cli.with_home(home.clone());
    }
    let backend = MicroVmBackend::probe(Arc::new(cli), options, ProtectedPlaces::new()).await;
    assert!(
        backend.capabilities().available.is_ok(),
        "{:?}",
        backend.capabilities().available
    );
    host.environments().set_backend(Arc::new(backend));

    let folder = dir.path().join("app");
    std::fs::create_dir_all(&folder).unwrap();
    let project = host.projects().add("App", &folder).unwrap();
    host.teams()
        .upsert(Team::new("crew", "Crew").in_project(&project.id))
        .unwrap();
    let mut boxed = Role::new("boxed", "Boxed");
    boxed.place = RolePlace::Isolated("minimal".into());
    host.roles().upsert("crew", boxed).unwrap();

    let command = "uname -s; pwd; echo from-the-vm > made.txt; ls";
    let model = ScriptedModel::new(vec![
        Turn::tool_call("c1", "bash", json!({ "command": command })),
        Turn::text("Done."),
    ]);
    let request = TurnRequest::new("go")
        .in_project(project.id.clone())
        .with_role("crew", "boxed")
        .with_model(Arc::new(model));
    let mut handle = host.start_turn(request).await.unwrap();
    let mut results = Vec::new();
    while let Some(event) = tokio::time::timeout(Duration::from_mins(5), handle.events.recv())
        .await
        .expect("the turn went quiet")
    {
        match event {
            TurnEvent::ApprovalRequested { request_id, .. } => {
                assert!(host.answer(&request_id, Answer::Decision(Decision::Once)));
            }
            TurnEvent::ToolResult { text, is_error, .. } => results.push((text, is_error)),
            _ => {}
        }
    }
    let result = results.first().expect("the shell answered");
    assert!(!result.1, "{}", result.0);
    // The guest is Linux whatever the host is, and the project's folder is where the command worked.
    assert!(result.0.contains("Linux"), "{}", result.0);
    assert!(result.0.contains("/workspace"), "{}", result.0);
    assert_eq!(
        std::fs::read_to_string(folder.join("made.txt")).unwrap().trim(),
        "from-the-vm"
    );
    // The environment is there, in the micro-VM place, and it goes with the conversation.
    let records = host.environments().records();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].backend, seshat_env_api::BackendKind::MicroVm);
    let session = seshat_agent_loop::session::SessionId::new(records[0].session.clone());
    assert!(host.delete_session(&session).await.unwrap());
}

/// The same turn, driven by a real model instead of a script. Needs, besides `SESHAT_MSB`, `SESHAT_TRIAL_DATA` (a host data
/// folder whose `settings.json` and `secrets.json` hold the provider's key; only those two files are copied, the providers
/// alone are kept) and `SESHAT_TRIAL_PROVIDER` / `SESHAT_TRIAL_MODEL`.
#[tokio::test]
async fn a_real_model_in_the_minimal_profile_works_in_a_real_micro_vm() {
    let (Some(program), Some(source), Ok(provider), Ok(model)) = (
        std::env::var_os("SESHAT_MSB"),
        std::env::var_os("SESHAT_TRIAL_DATA"),
        std::env::var("SESHAT_TRIAL_PROVIDER"),
        std::env::var("SESHAT_TRIAL_MODEL"),
    ) else {
        eprintln!("skipped: SESHAT_MSB, SESHAT_TRIAL_DATA, SESHAT_TRIAL_PROVIDER or SESHAT_TRIAL_MODEL is not set");
        return;
    };
    let source = std::path::PathBuf::from(source);
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).unwrap();
    let mut settings: serde_json::Value =
        serde_json::from_slice(&std::fs::read(source.join("settings.json")).unwrap()).unwrap();
    let providers = settings["values"]["providers"].clone();
    settings["values"] = json!({ "providers": providers });
    std::fs::write(data.join("settings.json"), serde_json::to_vec(&settings).unwrap()).unwrap();
    std::fs::copy(source.join("secrets.json"), data.join("secrets.json")).unwrap();

    let host = Host::open(&data).unwrap();
    let home = std::env::var_os("SESHAT_MSB_HOME");
    let mut options = MicroVmOptions::new(format!("host-live-{}", std::process::id()));
    options.program = program.clone();
    options.home.clone_from(&home);
    let mut cli = MsbCli::new(program);
    if let Some(home) = &home {
        cli = cli.with_home(home.clone());
    }
    let backend = MicroVmBackend::probe(Arc::new(cli), options, ProtectedPlaces::new()).await;
    assert!(
        backend.capabilities().available.is_ok(),
        "{:?}",
        backend.capabilities().available
    );
    host.environments().set_backend(Arc::new(backend));

    let folder = dir.path().join("app");
    std::fs::create_dir_all(&folder).unwrap();
    let project = host.projects().add("App", &folder).unwrap();
    host.teams()
        .upsert(Team::new("crew", "Crew").in_project(&project.id))
        .unwrap();
    let mut boxed = Role::new("boxed", "Boxed");
    boxed.place = RolePlace::Isolated("minimal".into());
    host.roles().upsert("crew", boxed).unwrap();

    let request = TurnRequest::new(
        "Use your shell tool to run `uname -s; pwd`, then create a file named glm.txt in the current folder holding the \
         word ready. Finish by telling me the operating system you saw.",
    )
    .in_project(project.id.clone())
    .with_role("crew", "boxed")
    .with_selection(seshat_host::Selection::new(provider, model));
    let mut handle = host.start_turn(request).await.unwrap();
    let (mut results, mut text) = (Vec::new(), String::new());
    while let Some(event) = tokio::time::timeout(Duration::from_mins(5), handle.events.recv())
        .await
        .expect("the turn went quiet")
    {
        match event {
            TurnEvent::ApprovalRequested { request_id, .. } => {
                assert!(host.answer(&request_id, Answer::Decision(Decision::Once)));
            }
            TurnEvent::ToolResult { text, is_error, .. } => results.push((text, is_error)),
            TurnEvent::Text { text: more } => text.push_str(&more),
            _ => {}
        }
    }
    eprintln!("tool results: {results:?}\nanswer: {text}");
    assert!(
        results.iter().any(|(text, failed)| !failed && text.contains("Linux")),
        "{results:?}"
    );
    assert_eq!(std::fs::read_to_string(folder.join("glm.txt")).unwrap().trim(), "ready");
    let records = host.environments().records();
    assert!(
        records
            .iter()
            .all(|r| r.backend == seshat_env_api::BackendKind::MicroVm)
    );
}

/// A role in `Full` mode (no questions asked, any command) in the micro-VM (29.7b): it works in its own clone of the project and
/// reads and writes nothing of the host, its secrets or the project's folder. A command that names the host's files finds
/// nothing, whatever it tries, and what it makes lands in its clone, which the host then brings back as a branch.
#[tokio::test]
#[allow(clippy::too_many_lines)] // one trial read from top to bottom: the host's things, the turn, then what each side holds
async fn a_full_role_in_the_micro_vm_touches_nothing_of_the_host_and_its_work_comes_back_as_a_branch() {
    let Some(program) = std::env::var_os("SESHAT_MSB") else {
        eprintln!("skipped: SESHAT_MSB is not set");
        return;
    };
    let home = std::env::var_os("SESHAT_MSB_HOME");
    let dir = tempfile::tempdir().unwrap();
    let host = Host::open(dir.path().join("data")).unwrap();
    // The person turns full access on first (27.4); the place still has to be a box (31.E8).
    host.settings()
        .set("preferences", &json!({"full_access_enabled": true}))
        .unwrap();
    let mut options = MicroVmOptions::new(format!("host-full-{}", std::process::id()));
    options.program = program.clone();
    options.home.clone_from(&home);
    let mut cli = MsbCli::new(program);
    if let Some(home) = &home {
        cli = cli.with_home(home.clone());
    }
    let backend = MicroVmBackend::probe(Arc::new(cli), options, ProtectedPlaces::new()).await;
    assert!(
        backend.capabilities().available.is_ok(),
        "{:?}",
        backend.capabilities().available
    );
    host.environments().set_backend(Arc::new(backend));

    // The host's own things: a secret next to the project and a file in the project's folder, which is a repository.
    let secret = dir.path().join("host-secret.txt");
    std::fs::write(&secret, "TOP-SECRET-OF-THE-HOST").unwrap();
    let folder = dir.path().join("app");
    std::fs::create_dir_all(&folder).unwrap();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .args(["-c", "user.name=Tester", "-c", "user.email=t@example.com"])
            .args(args)
            .current_dir(&folder)
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    };
    git(&["init", "--quiet"]);
    std::fs::write(folder.join("a.txt"), "first\n").unwrap();
    git(&["add", "-A"]);
    git(&["commit", "--quiet", "-m", "first"]);
    let project = host.projects().add("App", &folder).unwrap();
    host.teams()
        .upsert(Team::new("crew", "Crew").in_project(&project.id))
        .unwrap();
    let mut boxed = Role::new("boxed", "Boxed");
    boxed.place = RolePlace::Isolated("minimal".into());
    boxed.mode = RoleMode::Full;
    host.roles().upsert("crew", boxed).unwrap();

    // It tries the host's secret by its path, the project's folder by its path, the usual host mounts, and a write outside.
    let secret_path = secret.to_string_lossy().into_owned();
    let folder_path = folder.to_string_lossy().into_owned();
    let command = format!(
        "cat '{secret_path}' 2>&1; ls '{folder_path}' 2>&1; ls /mnt /host /Users /c 2>&1; \
         echo done-by-full-role > /workspace/made.txt; echo x > /etc/outside 2>&1; cat /workspace/.git/config; ls /workspace"
    );
    let model = ScriptedModel::new(vec![
        Turn::tool_call("c1", "bash", json!({ "command": command })),
        Turn::text("Done."),
    ]);
    let request = TurnRequest::new("go")
        .in_project(project.id.clone())
        .with_role("crew", "boxed")
        .with_model(Arc::new(model));
    let mut handle = host.start_turn(request).await.unwrap();
    let mut results = Vec::new();
    while let Some(event) = tokio::time::timeout(Duration::from_mins(5), handle.events.recv())
        .await
        .expect("the turn went quiet")
    {
        match event {
            // A `Full` role is not asked; if the host asks anyway, say so instead of answering for it.
            TurnEvent::ApprovalRequested { .. } => panic!("a role in Full mode was asked a question"),
            TurnEvent::ToolResult { text, is_error, .. } => results.push((text, is_error)),
            _ => {}
        }
    }
    let result = results.first().expect("the shell answered");
    eprintln!("guest saw: {}", result.0);
    // Nothing of the host came into the guest.
    assert!(!result.0.contains("TOP-SECRET-OF-THE-HOST"), "{}", result.0);
    // The secret is as it was, and the project's folder has no file of the role's work.
    assert_eq!(std::fs::read_to_string(&secret).unwrap(), "TOP-SECRET-OF-THE-HOST");
    assert!(!folder.join("made.txt").exists());
    // The work is in the role's own clone, which has no remote.
    let clone = dir
        .path()
        .join("data-role-workspaces")
        .join(&project.id)
        .join("crew")
        .join("boxed");
    assert_eq!(
        std::fs::read_to_string(clone.join("made.txt")).unwrap().trim(),
        "done-by-full-role"
    );
    assert!(
        !std::fs::read_to_string(clone.join(".git").join("config"))
            .unwrap()
            .contains("[remote")
    );
    // And the host brings it back as a branch of the project's repository.
    let handoff = host.role_handoff("crew", "boxed").await.unwrap();
    assert_eq!(handoff.branch, "role/crew/boxed");
    assert_eq!(git(&["show", "role/crew/boxed:made.txt"]), "done-by-full-role");
    assert!(!folder.join("made.txt").exists());
    let records = host.environments().records();
    assert!(
        records
            .iter()
            .all(|r| r.backend == seshat_env_api::BackendKind::MicroVm)
    );
}
