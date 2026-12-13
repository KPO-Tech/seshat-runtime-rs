//! Waking the roles (29.3c), end to end: a message to a role starts one turn of that role, in its own session, with what waits
//! for it, and the messages are read once it went well.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::time::Duration;

use seshat_host::{Host, MailKind, MailTo, NewSession, Role, Team, TeamAskState, TurnRequest, WakeTemplate};
use seshat_model_api::{ScriptedModel, Turn};
use tokio_util::sync::CancellationToken;

fn setup(dir: &tempfile::TempDir) -> (Arc<Host>, String) {
    let host = Arc::new(Host::open(dir.path().join("data")).unwrap());
    let folder = dir.path().join("app");
    std::fs::create_dir_all(&folder).unwrap();
    let project = host.projects().add("App", &folder).unwrap();
    host.teams()
        .upsert(Team::new("crew", "Crew").in_project(&project.id))
        .unwrap();
    for (id, name) in [("lead", "Lead"), ("dev", "Developer")] {
        host.roles().upsert("crew", Role::new(id, name)).unwrap();
    }
    (host, project.id)
}

fn template() -> WakeTemplate {
    Arc::new(|text: String| {
        TurnRequest::new(text).with_model(Arc::new(ScriptedModel::new(vec![Turn::text("Understood.")])))
    })
}

async fn until(what: &str, mut ready: impl FnMut() -> bool) {
    for _ in 0..200 {
        if ready() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("it did not happen: {what}");
}

#[tokio::test]
async fn a_message_from_the_person_wakes_the_role_which_works_in_a_session_of_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let (host, project) = setup(&dir);
    let conversation = host
        .sessions()
        .create(NewSession {
            project: Some(project),
            ..NewSession::default()
        })
        .await
        .unwrap()
        .id;
    let stop = CancellationToken::new();
    tokio::spawn(Arc::clone(&host).run_wakeups(template(), stop.clone()));

    host.mailbox_send(
        &conversation,
        "crew",
        Some(vec!["dev".into()]),
        MailKind::Message,
        "Please fix the login page.",
    )
    .unwrap();
    // The queue holds one wake-up for the role, then none once its turn has ended.
    until("the wake-up was served", || {
        host.mailbox_unread("crew", "dev").unwrap() == 0 && host.wakeups().is_empty()
    })
    .await;
    stop.cancel();

    let cards = host.role_sessions(&conversation).await.unwrap();
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].role, "dev");
    // The turn began from what waited: its text, then the answer.
    assert_eq!(cards[0].session.message_count, 2);
    let session = host
        .sessions()
        .store()
        .load(&cards[0].session.id)
        .await
        .unwrap()
        .unwrap();
    let first = format!("{:?}", session.messages[0]);
    assert!(first.contains("Please fix the login page."), "{first}");
    assert!(first.contains("the person's own word"), "{first}");
}

#[tokio::test]
async fn a_flood_of_messages_is_one_turn_of_the_role() {
    let dir = tempfile::tempdir().unwrap();
    let (host, project) = setup(&dir);
    let conversation = host
        .sessions()
        .create(NewSession {
            project: Some(project),
            ..NewSession::default()
        })
        .await
        .unwrap()
        .id;
    // Nothing serves the queue yet: five messages, one wake-up.
    for number in 0..5 {
        host.mailbox_send(
            &conversation,
            "crew",
            Some(vec!["dev".into()]),
            MailKind::Message,
            &format!("note {number}"),
        )
        .unwrap();
    }
    assert_eq!(host.wakeups().len(), 1);
    let stop = CancellationToken::new();
    tokio::spawn(Arc::clone(&host).run_wakeups(template(), stop.clone()));
    until("the wake-up was served", || {
        host.mailbox_unread("crew", "dev").unwrap() == 0 && host.wakeups().is_empty()
    })
    .await;
    stop.cancel();
    let cards = host.role_sessions(&conversation).await.unwrap();
    assert_eq!(cards[0].session.message_count, 2, "one turn read all five");
}

/// The shell's tool name on this system.
fn shell() -> &'static str {
    if cfg!(windows) { "powershell" } else { "bash" }
}

#[tokio::test]
async fn a_danger_in_a_woken_turn_is_asked_of_the_person_and_runs_once_when_approved() {
    let dir = tempfile::tempdir().unwrap();
    let (host, project) = setup(&dir);
    let mut dev = Role::new("dev", "Developer");
    dev.reports_to = Some("lead".into());
    host.roles().upsert("crew", dev).unwrap();
    let conversation = host
        .sessions()
        .create(NewSession {
            project: Some(project),
            ..NewSession::default()
        })
        .await
        .unwrap()
        .id;
    // The developer always tries the same merge, a danger Autonomous asks about; the lead only acknowledges.
    let template: WakeTemplate = Arc::new(|text: String| {
        let turns = if text.contains("waits for the person's approval") {
            vec![Turn::text("Noted.")]
        } else {
            vec![
                Turn::tool_call(
                    "c1",
                    shell(),
                    serde_json::json!({"command": "git merge no-such-branch-29", "description": "merge"}),
                ),
                Turn::text("Done what I could."),
            ]
        };
        TurnRequest::new(text).with_model(Arc::new(ScriptedModel::new(turns)))
    });
    let stop = CancellationToken::new();
    tokio::spawn(Arc::clone(&host).run_wakeups(template, stop.clone()));

    host.mailbox_send(
        &conversation,
        "crew",
        Some(vec!["dev".into()]),
        MailKind::Message,
        "Merge the branch.",
    )
    .unwrap();
    // Found in the owner's trial (2026-12-10): no one watches a woken turn, so its approval would wait unseen. It is refused
    // at once, asked of the person in the journal, and the lead is told.
    until("the danger was asked of the person", || {
        host.team_asks("crew").len() == 1 && host.wakeups().is_empty()
    })
    .await;
    let ask = &host.team_asks("crew")[0];
    assert_eq!((ask.role.as_str(), ask.state), ("dev", TeamAskState::Waiting));
    assert!(ask.reason.contains("merge"), "{}", ask.reason);
    let log = host.mailbox_log("crew").unwrap();
    let to_person: Vec<_> = log
        .iter()
        .filter(|message| message.from == "host" && message.to == MailTo::Person)
        .collect();
    assert_eq!(to_person.len(), 1, "{log:?}");
    assert!(to_person[0].body.contains(&ask.id), "{}", to_person[0].body);
    assert!(
        log.iter()
            .any(|message| message.from == "host" && message.to == MailTo::Roles(vec!["lead".into()])),
        "the lead is told: {log:?}"
    );
    let card = host
        .role_sessions(&conversation)
        .await
        .unwrap()
        .into_iter()
        .find(|card| card.role == "dev")
        .unwrap();
    let first = host.sessions().store().load(&card.session.id).await.unwrap().unwrap();
    assert!(
        format!("{:?}", first.messages).contains("needs the person's approval"),
        "the role is told why"
    );

    // Approved, the role is woken, runs that very call once, and the grant is used.
    host.answer_team_ask("crew", &ask.id, true).unwrap();
    assert!(host.answer_team_ask("crew", &ask.id, true).is_err(), "answered once");
    until("the approved call ran", || {
        host.team_asks("crew")[0].state == TeamAskState::Used && host.wakeups().is_empty()
    })
    .await;
    stop.cancel();
    assert_eq!(host.team_asks("crew").len(), 1, "not asked again");
}

#[tokio::test]
async fn a_woken_roles_question_goes_to_the_person_and_the_role_is_told_how_the_answer_comes() {
    let dir = tempfile::tempdir().unwrap();
    let (host, project) = setup(&dir);
    let conversation = host
        .sessions()
        .create(NewSession {
            project: Some(project),
            ..NewSession::default()
        })
        .await
        .unwrap()
        .id;
    let template: WakeTemplate = Arc::new(|text: String| {
        let turns = vec![
            Turn::tool_call(
                "q1",
                "ask_user_question",
                serde_json::json!({"questions": [{
                    "question": "Which colour for the header?",
                    "header": "Colour",
                    "options": [
                        {"label": "Blue", "description": "calm"},
                        {"label": "Orange", "description": "warm"}
                    ]
                }]}),
            ),
            Turn::text("Asked."),
        ];
        TurnRequest::new(text).with_model(Arc::new(ScriptedModel::new(turns)))
    });
    let stop = CancellationToken::new();
    tokio::spawn(Arc::clone(&host).run_wakeups(template, stop.clone()));

    host.mailbox_send(
        &conversation,
        "crew",
        Some(vec!["dev".into()]),
        MailKind::Message,
        "Style the header.",
    )
    .unwrap();
    // Found while finishing 29.4 (2026-12-10): a woken role's question was answered as unanswered and no one saw it.
    until("the question was passed on", || {
        host.mailbox_log("crew")
            .unwrap()
            .iter()
            .any(|message| message.from == "host" && message.to == MailTo::Person)
            && host.wakeups().is_empty()
    })
    .await;
    stop.cancel();
    let log = host.mailbox_log("crew").unwrap();
    let question = log.iter().find(|message| message.to == MailTo::Person).unwrap();
    assert!(question.body.starts_with("`dev` asks you"), "{}", question.body);
    assert!(
        question.body.contains("Which colour for the header?") && question.body.contains("- Orange: warm"),
        "{}",
        question.body
    );
    let card = host
        .role_sessions(&conversation)
        .await
        .unwrap()
        .into_iter()
        .find(|card| card.role == "dev")
        .unwrap();
    let session = host.sessions().store().load(&card.session.id).await.unwrap().unwrap();
    assert!(
        format!("{:?}", session.messages).contains("their answer will come to you as a message from the person"),
        "the role is told how the answer comes"
    );
}
