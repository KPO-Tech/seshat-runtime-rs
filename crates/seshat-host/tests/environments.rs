//! Which place a session's commands run in (31.E3): the host's default when nothing says otherwise, a role's own choice
//! first, one environment per session, and a turn refused when its place cannot be had.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::time::Duration;

use seshat_env_api::mock::MockBackend;
use seshat_env_api::{BackendKind, EnvBackend as _};
use seshat_host::{Host, Role, RolePlace, Team, TurnEvent, TurnHandle, TurnRequest};
use seshat_model_api::{Model, ScriptedModel, Turn};

fn client(texts: usize) -> Arc<dyn Model> {
    Arc::new(ScriptedModel::new(
        (0..texts).map(|_| Turn::text("Done.")).collect::<Vec<_>>(),
    ))
}

async fn drain(handle: &mut TurnHandle) {
    while let Some(event) = tokio::time::timeout(Duration::from_secs(20), handle.events.recv())
        .await
        .expect("the turn went quiet")
    {
        let _ = matches!(event, TurnEvent::Started { .. });
    }
}

/// A host, and a project with a team `crew` of two roles: `home` works where the host does, `local` on the host itself.
fn setup(dir: &tempfile::TempDir) -> (Host, String) {
    let host = Host::open(dir.path().join("data")).unwrap();
    let folder = dir.path().join("app");
    std::fs::create_dir_all(&folder).unwrap();
    let project = host.projects().add("App", &folder).unwrap();
    host.teams()
        .upsert(Team::new("crew", "Crew").in_project(&project.id))
        .unwrap();
    host.roles().upsert("crew", Role::new("home", "Home")).unwrap();
    let mut local = Role::new("local", "Local");
    local.place = RolePlace::Host;
    host.roles().upsert("crew", local).unwrap();
    (host, project.id)
}

async fn turn(host: &Host, request: TurnRequest) -> seshat_core_types::Result<()> {
    let mut handle = host.start_turn(request.with_model(client(1))).await?;
    drain(&mut handle).await;
    Ok(())
}

#[tokio::test]
async fn a_session_with_no_placement_runs_where_the_host_does_and_each_session_has_its_own_environment() {
    let dir = tempfile::tempdir().unwrap();
    let (host, project) = setup(&dir);
    turn(&host, TurnRequest::new("one").in_project(project.clone()))
        .await
        .unwrap();
    turn(&host, TurnRequest::new("two").in_project(project)).await.unwrap();
    let records = host.environments().records();
    assert_eq!(records.len(), 2, "one environment for each conversation");
    assert!(records.iter().all(|record| record.backend == BackendKind::Host));
    assert_ne!(records[0].id, records[1].id);
    // An environment ends with its conversation.
    let session = seshat_agent_loop::session::SessionId::new(records[0].session.clone());
    assert!(host.delete_session(&session).await.unwrap());
    assert_eq!(host.environments().records().len(), 1);
}

#[tokio::test]
async fn a_role_follows_the_default_place_unless_it_asks_for_the_host() {
    let dir = tempfile::tempdir().unwrap();
    let (host, project) = setup(&dir);
    // The place the host gives by default, as the sandbox does while it runs.
    host.environments().set_backend(Arc::new(MockBackend::container()));
    host.environments().set_default(BackendKind::Mock);
    turn(&host, TurnRequest::new("plain").in_project(project.clone()))
        .await
        .unwrap();
    turn(
        &host,
        TurnRequest::new("home")
            .in_project(project.clone())
            .with_role("crew", "home"),
    )
    .await
    .unwrap();
    turn(
        &host,
        TurnRequest::new("local").in_project(project).with_role("crew", "local"),
    )
    .await
    .unwrap();
    let kinds: Vec<BackendKind> = host.environments().records().iter().map(|r| r.backend).collect();
    assert_eq!(
        kinds.iter().filter(|kind| **kind == BackendKind::Mock).count(),
        2,
        "{kinds:?}"
    );
    assert_eq!(
        kinds.iter().filter(|kind| **kind == BackendKind::Host).count(),
        1,
        "{kinds:?}"
    );
}

#[tokio::test]
async fn a_turn_whose_place_cannot_be_had_is_refused_and_nothing_falls_back_to_the_host() {
    let dir = tempfile::tempdir().unwrap();
    let (host, project) = setup(&dir);
    host.environments().set_default(BackendKind::Docker);
    let refused = turn(&host, TurnRequest::new("go").in_project(project)).await;
    let message = refused.unwrap_err().to_string();
    assert!(message.contains("no docker place"), "{message}");
    assert!(host.environments().records().is_empty());
}

#[tokio::test]
async fn the_host_has_the_bundled_profiles_and_names_the_files_it_left_out() {
    let dir = tempfile::tempdir().unwrap();
    let profiles = dir.path().join("data").join("env-profiles");
    std::fs::create_dir_all(&profiles).unwrap();
    // No registry is allowed yet, so a profile with an image is refused, and said so.
    std::fs::write(
        profiles.join("mine.json"),
        r#"{"id":"mine","title":"Mine","backends":["docker"],"image":"ghcr.io/seshat/dev@sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"}"#,
    )
    .unwrap();
    let host = Host::open(dir.path().join("data")).unwrap();
    let ids: Vec<&str> = host.env_profiles().list().map(|profile| profile.id.as_str()).collect();
    assert_eq!(ids, ["development", "minimal"]);
    let problems = host.env_profile_problems();
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(
        problems[0].starts_with("mine.json") && problems[0].contains("not allowed"),
        "{problems:?}"
    );
}

#[tokio::test]
async fn a_role_that_names_a_profile_the_host_does_not_have_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (host, project) = setup(&dir);
    let mut known = Role::new("known", "Known");
    known.place = RolePlace::Isolated("development".into());
    assert!(host.check_role_place(&known).is_ok());
    let mut unknown = Role::new("unknown", "Unknown");
    unknown.place = RolePlace::Isolated("nowhere".into());
    assert!(
        host.check_role_place(&unknown)
            .unwrap_err()
            .to_string()
            .contains("does not have")
    );
    host.roles().upsert("crew", unknown).unwrap();
    let refused = turn(
        &host,
        TurnRequest::new("go").in_project(project).with_role("crew", "unknown"),
    )
    .await;
    assert!(refused.unwrap_err().to_string().contains("does not have"));
}

/// A role in an isolated place: its profile says what it gets, the first of the profile's places that is there and usable
/// is the one it runs in, and when none is, the turn is refused and nothing runs on the host.
#[tokio::test]
async fn a_role_in_an_isolated_place_runs_in_the_first_place_of_its_profile_that_can_be_had() {
    let dir = tempfile::tempdir().unwrap();
    let (host, project) = setup(&dir);
    let mut boxed = Role::new("boxed", "Boxed");
    boxed.place = RolePlace::Isolated("minimal".into());
    host.roles().upsert("crew", boxed).unwrap();
    let ask = || {
        TurnRequest::new("go")
            .in_project(project.clone())
            .with_role("crew", "boxed")
    };

    // No place of the profile's is there: refused, with why, and nothing is made.
    let refused = turn(&host, ask()).await.unwrap_err().to_string();
    assert!(refused.contains("no docker place"), "{refused}");
    assert!(host.environments().records().is_empty());

    // Only the micro-VM place: it is the one used (a Windows machine has no container place).
    host.environments()
        .set_backend(Arc::new(MockBackend::container().with_kind(BackendKind::MicroVm)));
    turn(&host, ask()).await.unwrap();
    let kinds: Vec<BackendKind> = host.environments().records().iter().map(|r| r.backend).collect();
    assert_eq!(kinds, [BackendKind::MicroVm]);

    // A container place that cannot be used here is passed over, not an error, while another can be had. A new conversation
    // asks again.
    let mut unusable = MockBackend::container().capabilities();
    unusable.available = Err("no daemon".into());
    host.environments()
        .set_backend(Arc::new(MockBackend::new(unusable).with_kind(BackendKind::Docker)));
    turn(
        &host,
        TurnRequest::new("again")
            .in_project(project.clone())
            .with_role("crew", "boxed"),
    )
    .await
    .unwrap();
    assert_eq!(host.environments().records().len(), 2);
    assert!(
        host.environments()
            .records()
            .iter()
            .all(|r| r.backend == BackendKind::MicroVm)
    );

    // The container place, once usable, comes first.
    host.environments()
        .set_backend(Arc::new(MockBackend::container().with_kind(BackendKind::Docker)));
    turn(
        &host,
        TurnRequest::new("third").in_project(project).with_role("crew", "boxed"),
    )
    .await
    .unwrap();
    let docker = host
        .environments()
        .records()
        .iter()
        .filter(|r| r.backend == BackendKind::Docker)
        .count();
    assert_eq!(docker, 1);
}

/// The bundled `development` profile persists with the project: it gets the project's volume, so it needs a place that has volumes; a place that has
/// none refuses it, and nothing is made without it.
#[tokio::test]
async fn a_project_profile_needs_a_place_that_has_volumes() {
    let dir = tempfile::tempdir().unwrap();
    let (host, project) = setup(&dir);
    let mut keeper = Role::new("keeper", "Keeper");
    keeper.place = RolePlace::Isolated("development".into());
    host.roles().upsert("crew", keeper).unwrap();
    let ask = || {
        TurnRequest::new("go")
            .in_project(project.clone())
            .with_role("crew", "keeper")
    };

    let mut bare = MockBackend::container().capabilities();
    bare.volumes = false;
    host.environments()
        .set_backend(Arc::new(MockBackend::new(bare).with_kind(BackendKind::Docker)));
    let refused = turn(&host, ask()).await.unwrap_err().to_string();
    assert!(refused.contains("volume"), "{refused}");
    assert!(host.environments().records().is_empty());

    host.environments()
        .set_backend(Arc::new(MockBackend::container().with_kind(BackendKind::Docker)));
    turn(&host, ask()).await.unwrap();
    assert_eq!(host.environments().records().len(), 1);
}

#[tokio::test]
async fn a_turn_holds_its_environment_so_that_it_is_not_stopped_for_being_idle_while_it_runs() {
    let dir = tempfile::tempdir().unwrap();
    let (host, project) = setup(&dir);
    host.environments().set_backend(Arc::new(MockBackend::container()));
    host.environments().set_default(BackendKind::Mock);
    let mut handle = host
        .start_turn(TurnRequest::new("long").in_project(project).with_model(client(1)))
        .await
        .unwrap();
    let much_later = || std::time::Instant::now() + Duration::from_hours(1);
    assert!(
        host.environments().reap_idle(much_later()).await.is_empty(),
        "the turn is not over"
    );
    drain(&mut handle).await;
    assert_eq!(host.environments().reap_idle(much_later()).await.len(), 1);
}
