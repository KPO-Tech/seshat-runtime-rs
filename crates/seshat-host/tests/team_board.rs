//! A team on the project's board (29.4): a card has one holder, a role holds one card in progress, and what blocks a role goes
//! to the heads of the team.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use seshat_host::{Column, Host, MailKind, Mover, NewCard, Role, Team, TurnEvent, TurnRequest};
use seshat_model_api::{ScriptedModel, Turn};

fn setup(dir: &tempfile::TempDir) -> (Host, String) {
    let host = Host::open(dir.path().join("data")).unwrap();
    let folder = dir.path().join("app");
    std::fs::create_dir_all(&folder).unwrap();
    let project = host.projects().add("App", &folder).unwrap();
    host.teams()
        .upsert(Team::new("crew", "Crew").in_project(&project.id))
        .unwrap();
    host.roles().upsert("crew", Role::new("lead", "Lead")).unwrap();
    for (id, name) in [("dev", "Developer"), ("qa", "Tester")] {
        let mut role = Role::new(id, name);
        role.reports_to = Some("lead".into());
        host.roles().upsert("crew", role).unwrap();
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

fn card(host: &Host, project: &str, title: &str) -> String {
    host.boards()
        .add(
            project,
            NewCard {
                title: title.into(),
                ..NewCard::default()
            },
            Mover::Person,
        )
        .unwrap()
        .id
}

#[tokio::test]
async fn a_role_holds_one_card_in_progress_and_cannot_take_anothers() {
    let dir = tempfile::tempdir().unwrap();
    let (host, project) = setup(&dir);
    let (one, two) = (card(&host, &project, "One"), card(&host, &project, "Two"));
    let (said, failed) = as_role(&host, &project, "dev", "board_claim", json!({"card": one})).await;
    assert!(!failed && said.contains("yours"), "{said}");
    let held = host.boards().cards(&project).unwrap();
    let mine = held.iter().find(|c| c.id == one).unwrap();
    assert_eq!((mine.assignee.as_deref(), mine.column), (Some("dev"), Column::Doing));
    // A second card while the first is in progress, and a card another role holds: both refused.
    let (refused, failed) = as_role(&host, &project, "dev", "board_claim", json!({"card": two})).await;
    assert!(failed && refused.contains("already work"), "{refused}");
    let (refused, failed) = as_role(&host, &project, "qa", "board_claim", json!({"card": one})).await;
    assert!(failed && refused.contains("held by `dev`"), "{refused}");
    // Only a head takes a card from its holder.
    let (refused, failed) = as_role(
        &host,
        &project,
        "qa",
        "board_assign",
        json!({"card": one, "role": "qa"}),
    )
    .await;
    assert!(failed && refused.contains("only a head"), "{refused}");
    let (said, failed) = as_role(
        &host,
        &project,
        "lead",
        "board_assign",
        json!({"card": one, "role": "qa"}),
    )
    .await;
    assert!(!failed && said.contains("`qa`"), "{said}");
    let (refused, failed) = as_role(
        &host,
        &project,
        "lead",
        "board_assign",
        json!({"card": two, "role": "ghost"}),
    )
    .await;
    assert!(failed && refused.contains("no role"), "{refused}");
}

#[tokio::test]
async fn what_blocks_a_role_goes_to_the_heads_as_a_blocker_and_wakes_them() {
    let dir = tempfile::tempdir().unwrap();
    let (host, project) = setup(&dir);
    let one = card(&host, &project, "One");
    let (said, failed) = as_role(
        &host,
        &project,
        "dev",
        "board_blocked",
        json!({"card": one, "text": "I need the API key."}),
    )
    .await;
    assert!(!failed && said.contains("woken"), "{said}");
    let log = host.mailbox_log("crew").unwrap();
    assert_eq!(log.len(), 1);
    assert_eq!((log[0].from.as_str(), log[0].kind), ("dev", MailKind::Blocker));
    assert!(log[0].body.contains("I need the API key."));
    assert_eq!(host.mailbox_unread("crew", "lead").unwrap(), 1);
    assert_eq!(host.mailbox_unread("crew", "qa").unwrap(), 0);
    // A head with no other head has no one to tell.
    let (refused, failed) = as_role(
        &host,
        &project,
        "lead",
        "board_blocked",
        json!({"card": one, "text": "x"}),
    )
    .await;
    assert!(failed && refused.contains("no other head"), "{refused}");
}
