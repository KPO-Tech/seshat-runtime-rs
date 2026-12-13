//! A scheduled job for a role (29.3c): a run is a message of the host in the role's inbox and a wake-up of the role.
// Test code: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::time::Duration;

use seshat_host::{Host, NewJob, Role, RunStatus, Team, Trigger};
use seshat_model_api::CancellationToken;

#[tokio::test]
async fn a_job_for_a_role_leaves_its_task_in_the_inbox_and_wakes_the_role() {
    let dir = tempfile::tempdir().unwrap();
    let host = Arc::new(Host::open(dir.path().join("data")).unwrap());
    let folder = dir.path().join("app");
    std::fs::create_dir_all(&folder).unwrap();
    let project = host.projects().add("App", &folder).unwrap();
    host.teams()
        .upsert(Team::new("crew", "Crew").in_project(&project.id))
        .unwrap();
    host.teams().upsert(Team::new("loose", "Loose")).unwrap();
    host.roles().upsert("crew", Role::new("dev", "Dev")).unwrap();
    host.roles().upsert("loose", Role::new("ops", "Ops")).unwrap();
    let every = Trigger::Every { seconds: 3600 };

    // A role that is not there, and a team with no project, are refused when the job is made.
    assert!(
        host.schedule_role_job("crew", "ghost", NewJob::new("x", every.clone(), "t"))
            .is_err()
    );
    assert!(
        host.schedule_role_job("loose", "ops", NewJob::new("x", every.clone(), "t"))
            .is_err()
    );

    let job = host
        .schedule_role_job("crew", "dev", NewJob::new("Morning check", every, "Look at the board."))
        .unwrap();
    assert_eq!(job.role.as_ref().map(|r| r.role.as_str()), Some("dev"));
    let stop = CancellationToken::new();
    tokio::spawn(Arc::clone(&host).run_automation(stop.clone()));
    host.automation().run_now(&job.id).unwrap();
    let mut waited = 0;
    while host.wakeups().is_empty() {
        tokio::time::sleep(Duration::from_millis(100)).await;
        waited += 1;
        assert!(waited < 300, "the role was never woken");
    }
    stop.cancel();
    let wakes = host.wakeups();
    assert_eq!((wakes[0].team.as_str(), wakes[0].role.as_str()), ("crew", "dev"));
    let log = host.mailbox_log("crew").unwrap();
    assert_eq!(log.len(), 1);
    assert_eq!(log[0].from, "host");
    assert!(log[0].body.contains("Look at the board."), "{}", log[0].body);
    // The run is noted as done, and the job keeps the conversation its role's session hangs from.
    let after = host.automation().job(&job.id).unwrap();
    assert!(after.home.is_some());
    assert_eq!(host.automation().runs(&job.id)[0].status, RunStatus::Success);
}

#[tokio::test]
async fn a_role_schedules_work_for_a_role_of_its_own_team_only() {
    use serde_json::json;
    use seshat_host::{TurnEvent, TurnRequest};
    use seshat_model_api::{ScriptedModel, Turn};

    let dir = tempfile::tempdir().unwrap();
    let host = Host::open(dir.path().join("data")).unwrap();
    let folder = dir.path().join("app");
    std::fs::create_dir_all(&folder).unwrap();
    let project = host.projects().add("App", &folder).unwrap();
    host.teams()
        .upsert(Team::new("crew", "Crew").in_project(&project.id))
        .unwrap();
    for id in ["lead", "dev"] {
        host.roles().upsert("crew", Role::new(id, id)).unwrap();
    }
    let call = async |tool: &str, input: serde_json::Value| {
        let request = TurnRequest::new("go")
            .in_project(project.id.clone())
            .with_role("crew", "lead")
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
    };
    let (made, failed) = call(
        "role_schedule",
        json!({"name": "Stand-up", "task": "Say what you did.", "trigger_type": "interval", "interval": "24h",
               "role": "dev", "missed": "skip"}),
    )
    .await;
    assert!(!failed && made.contains("for `dev`"), "{made}");
    let jobs = host.automation().jobs();
    assert_eq!(jobs.len(), 1);
    let job = &jobs[0];
    assert_eq!(
        job.role.as_ref().map(|r| (r.team.as_str(), r.role.as_str())),
        Some(("crew", "dev"))
    );
    assert_eq!(job.missed, seshat_host::Missed::Skip);
    // A role that is not in the team is refused, and the list shows what was made.
    let (refused, failed) = call(
        "role_schedule",
        json!({"name": "x", "task": "t", "trigger_type": "interval", "interval": "1h", "role": "ghost"}),
    )
    .await;
    assert!(failed, "{refused}");
    let (listed, failed) = call("role_jobs", json!({})).await;
    assert!(
        !failed && listed.contains("Stand-up") && listed.contains("`dev`"),
        "{listed}"
    );
    assert_eq!(host.automation().jobs().len(), 1);
}
