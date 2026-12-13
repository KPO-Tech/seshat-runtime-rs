//! A turn started as a role (29.1), with a scripted model: it carries only the role's tools and skills, runs in the role's
//! mode, and is refused when what the role asks for does not exist yet.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use seshat_host::{Host, Role, RoleMode, RolePlace, Team, TurnEvent, TurnHandle, TurnRequest};
use seshat_model_api::{Model, ScriptedModel, Turn};

fn write_skill(dir: &Path, name: &str) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(
        dir.join("SKILL.md"),
        format!("---\nname: {name}\ndescription: The {name} skill.\n---\nDo {name}.\n"),
    )
    .unwrap();
}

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

/// A host with two skills, a project with a team called `crew`, and the project's id.
fn setup(dir: &tempfile::TempDir) -> (Host, String) {
    let data = dir.path().join("data");
    write_skill(&data.join("skills").join("alpha"), "alpha");
    write_skill(&data.join("skills").join("beta"), "beta");
    let host = Host::open(&data).unwrap();
    let folder = dir.path().join("app");
    std::fs::create_dir_all(&folder).unwrap();
    let project = host.projects().add("App", &folder).unwrap();
    host.teams()
        .upsert(Team::new("crew", "Crew").in_project(&project.id))
        .unwrap();
    (host, project.id)
}

#[tokio::test]
async fn a_role_carries_only_its_tools_its_skills_and_its_identity() {
    let dir = tempfile::tempdir().unwrap();
    let (host, project) = setup(&dir);
    let mut role = Role::new("ada", "Ada");
    role.title = "CTO".into();
    role.identity = "Choose the simplest design.".into();
    role.tools = Some(vec!["read_file".into(), "skill".into()]);
    role.skills = vec!["alpha".into()];
    host.roles().upsert("crew", role).unwrap();

    let (model, client) = scripted(vec![Turn::text("Done.")]);
    let mut handle = host
        .start_turn(
            TurnRequest::new("go")
                .in_project(project)
                .with_role("crew", "ada")
                .with_model(client),
        )
        .await
        .unwrap();
    drain(&mut handle).await;

    let request = &model.requests()[0];
    let mut tools: Vec<&str> = request.tools.iter().map(|t| t.name.as_str()).collect();
    tools.sort_unstable();
    assert_eq!(tools, ["read_file", "skill"], "only the tools the role may use");
    let system = request.system.as_deref().unwrap();
    assert!(system.contains("You are Ada, the CTO of a team of agents."), "{system}");
    assert!(system.contains("Choose the simplest design."));
    assert!(system.contains("alpha"), "the skill it is allowed is offered");
    assert!(!system.contains("beta"), "a skill outside its list is not even named");
}

#[tokio::test]
async fn a_role_with_no_skill_starts_none() {
    let dir = tempfile::tempdir().unwrap();
    let (host, project) = setup(&dir);
    host.roles().upsert("crew", Role::new("nia", "Nia")).unwrap();

    let (model, client) = scripted(vec![Turn::text("Done.")]);
    let mut handle = host
        .start_turn(
            TurnRequest::new("go")
                .in_project(project)
                .with_role("crew", "nia")
                .with_model(client),
        )
        .await
        .unwrap();
    drain(&mut handle).await;
    let request = &model.requests()[0];
    let system = request.system.as_deref().unwrap();
    assert!(!system.contains("alpha") && !system.contains("beta"), "{system}");
    assert!(
        request.tools.iter().all(|tool| tool.name != "skill"),
        "no skill listed: no skill tool"
    );
}

#[tokio::test]
async fn a_read_only_role_cannot_change_anything_whatever_the_request_asks() {
    let dir = tempfile::tempdir().unwrap();
    let (host, project) = setup(&dir);
    let mut role = Role::new("rex", "Rex");
    role.mode = RoleMode::ReadOnly;
    host.roles().upsert("crew", role).unwrap();

    let (_model, client) = scripted(vec![
        Turn::tool_call(
            "c1",
            "write_file",
            serde_json::json!({"path": "hacked.txt", "content": "x"}),
        ),
        Turn::text("Done."),
    ]);
    let mut handle = host
        .start_turn(
            TurnRequest::new("go")
                .in_project(project.clone())
                .with_mode(seshat_host::PermissionMode::Full)
                .with_role("crew", "rex")
                .with_model(client),
        )
        .await
        .unwrap();
    let events = drain(&mut handle).await;
    let folder = dir.path().join("app");
    assert!(!folder.join("hacked.txt").exists(), "{events:?}");
}

#[tokio::test]
async fn what_a_role_asks_for_and_does_not_exist_yet_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (host, project) = setup(&dir);
    let mut isolated = Role::new("iso", "Isa");
    isolated.place = RolePlace::Isolated("development".into());
    let mut full = Role::new("fre", "Fred");
    full.mode = RoleMode::Full;
    let mut off = Role::new("off", "Olga");
    off.enabled = false;
    for role in [isolated, full, off] {
        host.roles().upsert("crew", role).unwrap();
    }
    for id in ["iso", "fre", "off", "nobody"] {
        let (_model, client) = scripted(vec![Turn::text("never")]);
        let started = host
            .start_turn(
                TurnRequest::new("go")
                    .in_project(project.clone())
                    .with_role("crew", id)
                    .with_model(client),
            )
            .await;
        assert!(started.is_err(), "`{id}` must not start");
    }
    // A role belongs to a project: a conversation with none has no roles.
    let (_model, client) = scripted(vec![Turn::text("never")]);
    assert!(
        host.start_turn(TurnRequest::new("go").with_role("crew", "iso").with_model(client))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn a_team_of_another_project_or_that_does_not_exist_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (host, project) = setup(&dir);
    host.roles().upsert("crew", Role::new("ada", "Ada")).unwrap();
    let elsewhere = dir.path().join("other");
    std::fs::create_dir_all(&elsewhere).unwrap();
    let other = host.projects().add("Other", &elsewhere).unwrap();
    host.teams()
        .upsert(Team::new("away", "Away").in_project(&other.id))
        .unwrap();
    host.roles().upsert("away", Role::new("ada", "Ada")).unwrap();
    for team in ["away", "nobody"] {
        let (_model, client) = scripted(vec![Turn::text("never")]);
        let started = host
            .start_turn(
                TurnRequest::new("go")
                    .in_project(project.clone())
                    .with_role(team, "ada")
                    .with_model(client),
            )
            .await;
        assert!(started.is_err(), "a role of the team `{team}` must not start here");
    }
}

#[tokio::test]
async fn the_teams_of_a_project_and_their_roles_go_with_it() {
    let dir = tempfile::tempdir().unwrap();
    let (host, project) = setup(&dir);
    host.roles().upsert("crew", Role::new("ada", "Ada")).unwrap();
    assert_eq!(host.roles().list("crew").unwrap().len(), 1);
    host.remove_project(&project).await.unwrap();
    assert!(host.teams().list(None).unwrap().is_empty());
    assert!(host.roles().list("crew").unwrap().is_empty());
}

#[tokio::test]
async fn removing_a_team_removes_its_roles() {
    let dir = tempfile::tempdir().unwrap();
    let (host, _project) = setup(&dir);
    host.roles().upsert("crew", Role::new("ada", "Ada")).unwrap();
    assert!(host.remove_team("crew").unwrap());
    assert!(!host.remove_team("crew").unwrap());
    assert!(host.roles().list("crew").unwrap().is_empty());
}

#[tokio::test]
async fn a_team_of_no_project_runs_in_the_conversations_project() {
    let dir = tempfile::tempdir().unwrap();
    let (host, project) = setup(&dir);
    host.teams().upsert(Team::new("free", "Free")).unwrap();
    host.roles().upsert("free", Role::new("ada", "Ada")).unwrap();
    let (_model, client) = scripted(vec![Turn::text("Done.")]);
    let mut handle = host
        .start_turn(
            TurnRequest::new("go")
                .in_project(project)
                .with_role("free", "ada")
                .with_model(client),
        )
        .await
        .unwrap();
    drain(&mut handle).await;
}

#[tokio::test]
async fn a_role_gets_the_tools_to_share_files_only_when_its_list_names_them() {
    let dir = tempfile::tempdir().unwrap();
    let (host, project) = setup(&dir);
    let mut role = Role::new("ada", "Ada");
    role.tools = Some(vec![
        "read_file".into(),
        "artifact_publish".into(),
        "artifact_fetch".into(),
    ]);
    host.roles().upsert("crew", role).unwrap();

    let (model, client) = scripted(vec![Turn::text("Done.")]);
    let mut handle = host
        .start_turn(
            TurnRequest::new("go")
                .in_project(project)
                .with_role("crew", "ada")
                .with_model(client),
        )
        .await
        .unwrap();
    drain(&mut handle).await;

    let request = &model.requests()[0];
    let mut tools: Vec<&str> = request.tools.iter().map(|t| t.name.as_str()).collect();
    tools.sort_unstable();
    assert_eq!(
        tools,
        ["artifact_fetch", "artifact_publish", "read_file"],
        "not artifact_list: the list did not name it"
    );
}
