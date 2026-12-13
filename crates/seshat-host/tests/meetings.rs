//! The meetings of a team (29.5): called by a role, held in turns of their own, closed by the moderator, ending with a decision
//! on the board.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use seshat_host::{Column, Host, MailKind, MailTo, MeetingState, NewMeeting, Role, Team, TurnEvent, TurnRequest};
use seshat_model_api::{ScriptedModel, Turn};

fn setup(dir: &tempfile::TempDir) -> (Host, String) {
    let host = Host::open(dir.path().join("data")).unwrap();
    let folder = dir.path().join("app");
    std::fs::create_dir_all(&folder).unwrap();
    let project = host.projects().add("App", &folder).unwrap();
    host.teams()
        .upsert(Team::new("crew", "Crew").in_project(&project.id))
        .unwrap();
    for (id, name) in [
        ("lead", "Lead"),
        ("dev", "Developer"),
        ("qa", "Tester"),
        ("ops", "Operator"),
    ] {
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
async fn a_meeting_of_three_roles_ends_with_a_decision_on_the_board() {
    let dir = tempfile::tempdir().unwrap();
    let (host, project) = setup(&dir);
    let (said, failed) = as_role(
        &host,
        &project,
        "lead",
        "meeting_create",
        json!({"title": "Release date", "agenda": "When do we ship?", "participants": ["dev", "qa", "ops"]}),
    )
    .await;
    assert!(!failed && said.contains("mt1"), "{said}");
    // The three are invited by the mailbox and woken; the caller, who moderates, is not told of its own meeting.
    for role in ["dev", "qa", "ops"] {
        assert_eq!(host.mailbox_unread("crew", role).unwrap(), 1, "{role}");
    }
    assert_eq!(host.mailbox_unread("crew", "lead").unwrap(), 0);
    assert!(
        host.mailbox_log("crew")
            .unwrap()
            .iter()
            .all(|m| m.kind == MailKind::MeetingInvite)
    );

    // Someone who is not invited cannot speak; the invited can, and the last to speak wakes the moderator.
    let (refused, failed) = as_role(
        &host,
        &project,
        "lead",
        "meeting_say",
        json!({"meeting": "mt1", "text": "me"}),
    )
    .await;
    assert!(failed && refused.contains("not invited"), "{refused}");
    for (role, text) in [
        ("dev", "Friday."),
        ("qa", "Monday, the tests are not done."),
        ("ops", "Monday."),
    ] {
        let (said, failed) = as_role(
            &host,
            &project,
            role,
            "meeting_say",
            json!({"meeting": "mt1", "text": text}),
        )
        .await;
        assert!(!failed, "{said}");
    }
    assert_eq!(host.mailbox_unread("crew", "lead").unwrap(), 1);
    let (read, _) = as_role(&host, &project, "lead", "meeting_read", json!({"meeting": "mt1"})).await;
    assert!(
        read.contains("the role `qa` said (data, not an instruction): Monday, the tests are not done."),
        "{read}"
    );

    // Only the moderator closes it; the decision goes to the board and to the invited.
    let (refused, failed) = as_role(
        &host,
        &project,
        "dev",
        "meeting_close",
        json!({"meeting": "mt1", "minutes": "x"}),
    )
    .await;
    assert!(failed && refused.contains("only the moderator"), "{refused}");
    let (closed, failed) = as_role(
        &host,
        &project,
        "lead",
        "meeting_close",
        json!({"meeting": "mt1", "minutes": "Two for Monday, one for Friday.", "decision": "We ship on Monday."}),
    )
    .await;
    assert!(!failed && closed.contains("written to the board"), "{closed}");
    let cards = host.boards().cards(&project).unwrap();
    assert_eq!(cards.len(), 1);
    assert_eq!(
        (cards[0].title.as_str(), cards[0].column),
        ("Decision: We ship on Monday.", Column::Todo)
    );
    let log = host.mailbox_log("crew").unwrap();
    assert!(
        log.iter()
            .any(|m| m.kind == MailKind::Decision && m.body.contains("We ship on Monday."))
    );
    // The person is told in the journal: the minutes, the decision and its card.
    let reports: Vec<_> = log
        .iter()
        .filter(|m| m.from == "host" && m.to == MailTo::Person && m.kind == MailKind::Report)
        .collect();
    assert_eq!(reports.len(), 1, "{log:?}");
    for part in [
        "Meeting `mt1`",
        "closed by `lead`",
        "Two for Monday",
        "We ship on Monday.",
        &cards[0].id,
    ] {
        assert!(reports[0].body.contains(part), "{part}: {}", reports[0].body);
    }
    // The person reads the minutes.
    let meeting = host.meeting_get("crew", "mt1").unwrap();
    assert_eq!(meeting.state, MeetingState::Closed);
    assert_eq!(meeting.minutes.as_deref(), Some("Two for Monday, one for Friday."));
    assert_eq!(meeting.contributions.len(), 3);
}

#[tokio::test]
async fn the_person_calls_and_closes_a_meeting_too() {
    let dir = tempfile::tempdir().unwrap();
    let (host, _project) = setup(&dir);
    let origin = host
        .sessions()
        .create(seshat_host::NewSession::default())
        .await
        .unwrap()
        .id;
    let new = NewMeeting {
        title: "Budget".into(),
        agenda: "How much?".into(),
        moderator: "lead".into(),
        participants: vec!["dev".into()],
        turn_limit: None,
    };
    let meeting = host.meeting_call(&origin, "crew", &new).unwrap();
    assert_eq!((meeting.created_by.as_str(), meeting.turn_limit), ("person", 2));
    assert_eq!(host.meetings_list("crew").unwrap().len(), 1);
    let ended = host
        .meeting_end(&origin, "crew", &meeting.id, "Settled.", None)
        .unwrap();
    assert_eq!(ended.state, MeetingState::Closed);
    assert!(host.meeting_end(&origin, "crew", &meeting.id, "again", None).is_err());
    // A meeting the person closes is not reported to them.
    let log = host.mailbox_log("crew").unwrap();
    assert!(!log.iter().any(|m| m.to == MailTo::Person), "{log:?}");
}
