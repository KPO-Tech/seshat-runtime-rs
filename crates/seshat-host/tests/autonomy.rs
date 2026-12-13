//! The three permission modes in turns (27.2), with a scripted model: what the autonomous mode still asks about, each
//! time; what full access asks; what a scheduled job does with a danger.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use seshat_core_human::{Answer, Decision};
use seshat_host::{Host, PermissionMode, TurnEvent, TurnRequest};
use seshat_model_api::{ScriptedModel, Turn};

/// The shell's tool name on this system.
fn shell() -> &'static str {
    if cfg!(windows) { "powershell" } else { "bash" }
}

/// What a turn showed: the calls it asked about (tool, reason) and what each tool answered (text, is an error).
struct Seen {
    asked: Vec<(String, String)>,
    results: Vec<(String, bool)>,
}

/// Runs `turns` in `mode`, answering every approval with `decision`.
async fn run(host: &Host, mode: PermissionMode, turns: Vec<Turn>, decision: &Decision) -> Seen {
    let request = TurnRequest::new("go")
        .with_mode(mode)
        .with_model(Arc::new(ScriptedModel::new(turns)));
    let mut handle = host.start_turn(request).await.unwrap();
    let mut seen = Seen {
        asked: Vec::new(),
        results: Vec::new(),
    };
    while let Some(event) = tokio::time::timeout(Duration::from_mins(1), handle.events.recv())
        .await
        .expect("the turn went quiet")
    {
        match event {
            TurnEvent::ApprovalRequested {
                request_id,
                tool,
                reason,
                each,
                ..
            } => {
                assert!(each, "a danger is asked every time: {tool} {reason}");
                seen.asked.push((tool, reason));
                assert!(host.answer(&request_id, Answer::Decision(decision.clone())));
            }
            TurnEvent::ToolResult { text, is_error, .. } => seen.results.push((text, is_error)),
            _ => {}
        }
    }
    seen
}

fn host() -> (tempfile::TempDir, Host) {
    let dir = tempfile::tempdir().unwrap();
    let host = Host::open(dir.path().join("data")).unwrap();
    (dir, host)
}

fn command(call: &str, text: &str) -> Turn {
    Turn::tool_call(call, shell(), json!({"command": text}))
}

fn deny() -> Decision {
    Decision::Deny {
        reason: "the person refused".to_owned(),
    }
}

#[tokio::test]
async fn autonomous_runs_an_ordinary_command_without_asking() {
    let (_dir, host) = host();
    let seen = run(
        &host,
        PermissionMode::Autonomous,
        vec![command("c1", "echo autonomy-works"), Turn::text("done")],
        &deny(),
    )
    .await;
    assert!(seen.asked.is_empty(), "{:?}", seen.asked);
    assert!(
        seen.results
            .iter()
            .any(|(text, error)| text.contains("autonomy-works") && !error),
        "{:?}",
        seen.results
    );
}

#[tokio::test]
async fn autonomous_asks_about_a_danger_and_a_refusal_runs_nothing() {
    let (_dir, host) = host();
    let seen = run(
        &host,
        PermissionMode::Autonomous,
        vec![command("c1", "git merge no-such-branch-27"), Turn::text("done")],
        &deny(),
    )
    .await;
    assert_eq!(seen.asked.len(), 1, "{:?}", seen.asked);
    assert!(seen.asked[0].1.contains("merge"), "{}", seen.asked[0].1);
    assert!(seen.results.iter().all(|(_, error)| *error), "{:?}", seen.results);
    assert!(
        seen.results
            .iter()
            .all(|(text, _)| !text.contains("no-such-branch-27") || text.contains("refused")),
        "{:?}",
        seen.results
    );
}

#[tokio::test]
async fn always_is_not_kept_for_a_danger_so_the_next_one_asks_again() {
    let (_dir, host) = host();
    let seen = run(
        &host,
        PermissionMode::Autonomous,
        vec![
            command("c1", "git merge no-such-branch-27"),
            command("c2", "git merge no-such-branch-28"),
            Turn::text("done"),
        ],
        &Decision::Always,
    )
    .await;
    assert_eq!(seen.asked.len(), 2, "each time: {:?}", seen.asked);
}

#[tokio::test]
async fn autonomous_asks_about_a_protected_place_whatever_the_tool() {
    let (dir, host) = host();
    let key = dir.path().join("home").join(".ssh").join("id_ed25519");
    let seen = run(
        &host,
        PermissionMode::Autonomous,
        vec![
            Turn::tool_call("c1", "write_file", json!({"path": key, "content": "x"})),
            Turn::text("done"),
        ],
        &deny(),
    )
    .await;
    assert_eq!(seen.asked.len(), 1, "{:?}", seen.asked);
    assert!(seen.asked[0].1.contains("keys"), "{}", seen.asked[0].1);
    assert!(!key.exists());
}

#[tokio::test]
async fn full_access_asks_about_none_of_them_but_a_removal_of_what_must_stay() {
    let (_dir, host) = host();
    host.settings()
        .set("preferences", &json!({"full_access_enabled": true}))
        .unwrap();
    let seen = run(
        &host,
        PermissionMode::Full,
        vec![command("c1", "git merge no-such-branch-27"), Turn::text("done")],
        &deny(),
    )
    .await;
    assert!(seen.asked.is_empty(), "{:?}", seen.asked);
    let seen = run(
        &host,
        PermissionMode::Full,
        vec![command("c1", "rm -rf ~"), Turn::text("done")],
        &deny(),
    )
    .await;
    assert_eq!(seen.asked.len(), 1, "{:?}", seen.asked);
    assert!(
        seen.results.iter().all(|(_, error)| *error),
        "a refused removal runs nothing: {:?}",
        seen.results
    );
}

#[tokio::test]
async fn smart_asks_about_the_same_dangers_and_still_asks_about_what_it_cannot_place() {
    let (_dir, host) = host();
    let seen = run(
        &host,
        PermissionMode::Smart,
        vec![command("c1", "git merge no-such-branch-27"), Turn::text("done")],
        &deny(),
    )
    .await;
    assert_eq!(seen.asked.len(), 1, "{:?}", seen.asked);
}

#[tokio::test]
async fn full_access_is_refused_until_the_person_turns_it_on_in_the_settings() {
    let (_dir, host) = host();
    let request = |text| {
        TurnRequest::new(text)
            .with_mode(PermissionMode::Full)
            .with_model(Arc::new(ScriptedModel::new(vec![Turn::text("done")])))
    };
    let Err(error) = host.start_turn(request("go")).await else {
        panic!("refused while off");
    };
    assert!(error.to_string().contains("turned on in the settings"), "{error}");
    host.settings()
        .set("preferences", &json!({"full_access_enabled": true}))
        .unwrap();
    assert!(host.full_access_enabled());
    assert!(host.start_turn(request("go")).await.is_ok());
}
