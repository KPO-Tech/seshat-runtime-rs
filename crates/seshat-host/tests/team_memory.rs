//! The memory of a team as roles use it in turns (29.3b): what a role keeps for itself, what it shares, and what another role
//! can and cannot see.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use seshat_host::{Host, Role, Team, TurnEvent, TurnRequest};
use seshat_model_api::{ScriptedModel, Turn};

fn setup(dir: &tempfile::TempDir) -> (Host, String) {
    let host = Host::open(dir.path().join("data")).unwrap();
    let folder = dir.path().join("app");
    std::fs::create_dir_all(&folder).unwrap();
    let project = host.projects().add("App", &folder).unwrap();
    host.teams()
        .upsert(Team::new("crew", "Crew").in_project(&project.id))
        .unwrap();
    for (id, name) in [("dev", "Developer"), ("qa", "Tester")] {
        host.roles().upsert("crew", Role::new(id, name)).unwrap();
    }
    (host, project.id)
}

async fn as_role(host: &Host, project: &str, role: &str, tool: &str, input: serde_json::Value) -> (String, bool) {
    let request = TurnRequest::new("go")
        .in_project(project.to_owned())
        .with_role("crew", role)
        .with_model(Arc::new(ScriptedModel::new(vec![
            Turn::tool_call("c1", tool, input),
            Turn::text("Done."),
        ])));
    let mut handle = host.start_turn(request).await.unwrap();
    let mut result = None;
    while let Some(event) = tokio::time::timeout(Duration::from_secs(20), handle.events.recv())
        .await
        .expect("the turn went quiet")
    {
        if let TurnEvent::ToolResult { text, is_error, .. } = event {
            result = Some((text, is_error));
        }
    }
    result.expect("the tool answered")
}

#[tokio::test]
async fn what_a_role_keeps_is_its_own_and_what_it_shares_is_the_teams() {
    let dir = tempfile::tempdir().unwrap();
    let (host, project) = setup(&dir);
    let (kept, failed) = as_role(
        &host,
        &project,
        "dev",
        "team_memory_save",
        json!({"text": "The staging password is rotated on Mondays.", "key": "staging"}),
    )
    .await;
    assert!(!failed && kept.contains("for you alone"), "{kept}");
    let (shared, failed) = as_role(
        &host,
        &project,
        "dev",
        "team_memory_save",
        json!({"text": "We decided to use tabs.", "share": true}),
    )
    .await;
    assert!(!failed && shared.contains("Shared with the team"), "{shared}");

    // The other role finds the shared entry, written by `dev`, and never the private one.
    let (seen, failed) = as_role(&host, &project, "qa", "team_memory_search", json!({})).await;
    assert!(!failed, "{seen}");
    assert!(seen.contains("We decided to use tabs."), "{seen}");
    assert!(seen.contains("written by the role `dev`"), "{seen}");
    assert!(!seen.contains("staging password"), "{seen}");
    let (looked, _) = as_role(&host, &project, "qa", "team_memory_search", json!({"query": "staging"})).await;
    assert_eq!(looked, "Nothing found.");
    // The role itself finds both.
    let (own, _) = as_role(&host, &project, "dev", "team_memory_search", json!({})).await;
    assert!(own.contains("staging password") && own.contains("use tabs"), "{own}");

    // `qa` cannot forget what `dev` wrote; the person can see everything and forget anything.
    let id = host.team_memory_audit("crew").unwrap()[0].id.clone();
    let (refused, failed) = as_role(&host, &project, "qa", "team_memory_forget", json!({"id": id})).await;
    assert!(failed && refused.contains("no entry"), "{refused}");
    assert_eq!(host.team_memory_audit("crew").unwrap().len(), 2);
    host.team_memory_forget("crew", &id).unwrap();
    assert_eq!(host.team_memory_audit("crew").unwrap().len(), 1);
}

#[tokio::test]
async fn a_role_cannot_name_whose_memory_it_writes_and_the_person_shares_by_name() {
    let dir = tempfile::tempdir().unwrap();
    let (host, project) = setup(&dir);
    let (refused, failed) = as_role(
        &host,
        &project,
        "dev",
        "team_memory_save",
        json!({"text": "x", "author": "qa"}),
    )
    .await;
    assert!(failed && refused.contains("not valid"), "{refused}");
    let entry = host
        .team_memory_share("crew", Some("budget"), "The budget is fixed.")
        .unwrap();
    assert_eq!(entry.author, "person");
    let (seen, _) = as_role(&host, &project, "qa", "team_memory_search", json!({"query": "budget"})).await;
    assert!(seen.contains("written by the person"), "{seen}");
}
