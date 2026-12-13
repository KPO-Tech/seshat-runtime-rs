//! A role's session (29.2): one per role and conversation, with a history of its own, found again after a restart, and not
//! given to a role that cannot run there.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::time::Duration;

use seshat_agent_loop::permissions::{Mode, Policy};
use seshat_agent_loop::session::SessionId;
use seshat_host::{Host, NewSession, Role, Team, TurnRequest};
use seshat_model_api::{ScriptedModel, Turn};

/// A host, a project with a team `crew` of two roles, and a conversation of the project.
async fn setup(dir: &tempfile::TempDir) -> (Host, String, SessionId) {
    let host = Host::open(dir.path().join("data")).unwrap();
    let folder = dir.path().join("app");
    std::fs::create_dir_all(&folder).unwrap();
    let project = host.projects().add("App", &folder).unwrap();
    host.teams()
        .upsert(Team::new("crew", "Crew").in_project(&project.id))
        .unwrap();
    host.roles().upsert("crew", Role::new("cto", "Chief Tech")).unwrap();
    host.roles().upsert("crew", Role::new("dev", "Developer")).unwrap();
    let conversation = host
        .sessions()
        .create(NewSession {
            project: Some(project.id.clone()),
            ..NewSession::default()
        })
        .await
        .unwrap()
        .id;
    (host, project.id, conversation)
}

async fn say(host: &Host, session: &SessionId, role: &str, text: &str) {
    let request = TurnRequest::new(text)
        .in_session(session.clone())
        .with_role("crew", role)
        .with_model(Arc::new(ScriptedModel::new(vec![Turn::text("Noted.")])));
    let mut handle = host.start_turn(request).await.unwrap();
    while tokio::time::timeout(Duration::from_secs(20), handle.events.recv())
        .await
        .expect("the turn went quiet")
        .is_some()
    {}
}

#[tokio::test]
async fn a_role_has_one_session_of_its_own_under_its_conversation_and_keeps_its_history() {
    let dir = tempfile::tempdir().unwrap();
    let (host, _project, conversation) = setup(&dir).await;
    let cto = host.role_session(&conversation, "crew", "cto").await.unwrap();
    // Asked again, the role finds the session it has; another role has one of its own.
    assert_eq!(host.role_session(&conversation, "crew", "cto").await.unwrap(), cto);
    let dev = host.role_session(&conversation, "crew", "dev").await.unwrap();
    assert_ne!(dev, cto);

    say(&host, &cto, "cto", "first").await;
    say(&host, &cto, "cto", "second").await;
    let cards = host.role_sessions(&conversation).await.unwrap();
    assert_eq!(cards.len(), 2);
    let card = cards.iter().find(|card| card.role == "cto").unwrap();
    assert_eq!((card.team.as_str(), card.session.task.as_str()), ("crew", "Chief Tech"));
    // Two turns of a user and an answer each: the second carried on from the first.
    assert_eq!(card.session.message_count, 4);
    let other = cards.iter().find(|card| card.role == "dev").unwrap();
    assert_eq!(other.session.message_count, 0, "a role never reads another's history");
    // The role's sessions are the conversation's children, not conversations of their own.
    let listed = host.sessions().list(None).await.unwrap();
    assert_eq!(listed.len(), 1, "{listed:?}");
}

#[tokio::test]
async fn a_role_session_survives_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let (host, _project, conversation) = setup(&dir).await;
    let cto = host.role_session(&conversation, "crew", "cto").await.unwrap();
    say(&host, &cto, "cto", "remember").await;
    drop(host);
    let reopened = Host::open(dir.path().join("data")).unwrap();
    assert_eq!(reopened.role_session(&conversation, "crew", "cto").await.unwrap(), cto);
    let cards = reopened.role_sessions(&conversation).await.unwrap();
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].session.message_count, 2);
}

#[tokio::test]
async fn a_role_session_is_refused_where_the_role_cannot_run() {
    let dir = tempfile::tempdir().unwrap();
    let (host, _project, conversation) = setup(&dir).await;
    let why = |result: seshat_core_types::Result<SessionId>| result.unwrap_err().to_string();
    assert!(why(host.role_session(&conversation, "nowhere", "cto").await).contains("no team"));
    assert!(why(host.role_session(&conversation, "crew", "ghost").await).contains("no role"));
    let mut off = Role::new("off", "Off");
    off.enabled = false;
    host.roles().upsert("crew", off).unwrap();
    assert!(why(host.role_session(&conversation, "crew", "off").await).contains("turned off"));
    // A conversation with no project has no folder for a role to work in.
    let loose = host.sessions().create(NewSession::default()).await.unwrap().id;
    assert!(why(host.role_session(&loose, "crew", "cto").await).contains("has none"));
    // A team of another project does not work here.
    let folder = dir.path().join("other");
    std::fs::create_dir_all(&folder).unwrap();
    let other = host.projects().add("Other", &folder).unwrap();
    host.teams()
        .upsert(Team::new("away", "Away").in_project(&other.id))
        .unwrap();
    host.roles().upsert("away", Role::new("x", "X")).unwrap();
    assert!(why(host.role_session(&conversation, "away", "x").await).contains("another project"));
    assert!(host.role_sessions(&conversation).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_turn_in_a_role_session_runs_as_the_role_whether_or_not_it_asks() {
    let dir = tempfile::tempdir().unwrap();
    let (host, _project, conversation) = setup(&dir).await;
    let mut role = Role::new("cto", "Chief Tech");
    role.tools = Some(vec!["read_file".into()]);
    host.roles().upsert("crew", role).unwrap();
    let cto = host.role_session(&conversation, "crew", "cto").await.unwrap();

    // What a page sends: the session and a message, no role; then the same question asked again.
    let model = Arc::new(ScriptedModel::new(vec![Turn::text("Noted."), Turn::text("Again.")]));
    for request in [
        TurnRequest::new("go").in_session(cto.clone()),
        TurnRequest::regenerate(cto.clone()),
    ] {
        let mut handle = host.start_turn(request.with_model(model.clone())).await.unwrap();
        while handle.events.recv().await.is_some() {}
    }

    for request in model.requests() {
        let tools: Vec<&str> = request.tools.iter().map(|tool| tool.name.as_str()).collect();
        assert_eq!(tools, ["read_file"]);
        let system = request.system.unwrap();
        assert!(system.contains("You are Chief Tech"), "{system}");
        // Its team, by the ids its tools take, and as a head, how to lead it (29.4).
        assert!(system.contains("You are `cto` in the team \"Crew\""), "{system}");
        assert!(system.contains("- `dev` Developer, heads the team\n"), "{system}");
        assert!(system.contains("Leading the team"), "{system}");
    }
}

#[tokio::test]
async fn a_role_session_takes_no_other_role_no_rules_of_its_own_and_no_session_under_it() {
    let dir = tempfile::tempdir().unwrap();
    let (host, project, conversation) = setup(&dir).await;
    let cto = host.role_session(&conversation, "crew", "cto").await.unwrap();
    let model = || Arc::new(ScriptedModel::new(vec![Turn::text("Noted.")]));
    let refusal = async |request: TurnRequest| match host.start_turn(request.with_model(model())).await {
        Ok(_) => panic!("the turn started"),
        Err(why) => why.to_string(),
    };
    let ask = || TurnRequest::new("go").in_session(cto.clone());

    assert!(
        refusal(ask().with_role("crew", "dev"))
            .await
            .contains("belongs to the role")
    );
    let wide = Policy::new(Mode::Auto);
    assert!(refusal(ask().with_policy(wide)).await.contains("permission rules"));

    // A session under a role's (a sub-agent's, a workflow step's) would run without the role's limits.
    let under = host
        .sessions()
        .create(NewSession {
            project: Some(project),
            parent: Some(cto.as_str().to_owned()),
            parent_call: Some("call-1".to_owned()),
            ..NewSession::default()
        })
        .await
        .unwrap()
        .id;
    let request = TurnRequest::new("go").in_session(under);
    assert!(refusal(request).await.contains("under a role's session"));
}
