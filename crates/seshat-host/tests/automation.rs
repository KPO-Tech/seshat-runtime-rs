//! The scheduled jobs (18.9): the seven tools over a host's jobs, the state a job goes through, and the scheduler loop that
//! starts a run when one is due. The run itself needs a model: here none is chosen, so a run ends in the error it is
//! given, which is the path that has to leave the job in a sound state.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use seshat_agent_tools::{Tool, ToolContext};
use seshat_host::{Host, JobStatus, RunStatus};
use seshat_model_api::CancellationToken;

fn host() -> (tempfile::TempDir, Arc<Host>) {
    let dir = tempfile::tempdir().unwrap();
    let host = Arc::new(Host::open(dir.path().join("data")).unwrap());
    (dir, host)
}

#[allow(clippy::format_collect)]
async fn call(tools: &[Arc<dyn Tool>], name: &str, input: Value) -> (bool, String) {
    let tool = tools
        .iter()
        .find(|t| t.spec().name == name)
        .unwrap_or_else(|| panic!("no tool {name}"));
    let out = tool.call(input, &ToolContext::new(".", CancellationToken::new())).await;
    let text = out.content.iter().map(|c| format!("{c:?}")).collect::<String>();
    (out.is_error, text)
}

#[tokio::test]
async fn the_tools_make_list_change_and_delete_a_job() {
    let (_dir, host) = host();
    let tools = host.automation().tools();
    assert_eq!(tools.len(), 7);

    let (error, text) = call(
        &tools,
        "schedule_job",
        json!({"name": "Digest", "task": "Summarise the news", "trigger_type": "cron", "cron": "30 8 * * 1-5"}),
    )
    .await;
    assert!(!error, "{text}");
    assert!(text.contains("Digest") && text.contains("read-only"), "{text}");
    let job = host.automation().jobs().remove(0);
    assert_eq!(job.status, JobStatus::Active);
    assert!(job.next_run_at.is_some());

    let (_, listing) = call(&tools, "list_jobs", json!({})).await;
    assert!(
        listing.contains(&job.id) && listing.contains("cron `30 8 * * 1-5` (UTC)"),
        "{listing}"
    );

    let (error, text) = call(&tools, "update_job", json!({"job_id": job.id, "interval": "2h"})).await;
    assert!(error && text.contains("trigger_type"), "{text}");
    let (error, text) = call(
        &tools,
        "update_job",
        json!({"job_id": job.id, "trigger_type": "interval", "interval": "2h", "mode": "auto"}),
    )
    .await;
    assert!(!error, "{text}");
    let changed = host.automation().job(&job.id).unwrap();
    assert_eq!(changed.trigger.describe(), "every 2h");

    assert!(!call(&tools, "pause_job", json!({"job_id": job.id})).await.0);
    let paused = host.automation().job(&job.id).unwrap();
    assert_eq!((paused.status, paused.next_run_at), (JobStatus::Paused, None));
    assert!(call(&tools, "pause_job", json!({"job_id": "job-nope"})).await.0);
    assert!(!call(&tools, "resume_job", json!({"job_id": job.id})).await.0);
    assert!(host.automation().job(&job.id).unwrap().next_run_at.is_some());
    assert!(
        call(&tools, "resume_job", json!({"job_id": job.id})).await.0,
        "not paused any more"
    );

    assert!(!call(&tools, "delete_job", json!({"job_id": job.id})).await.0);
    assert!(host.automation().jobs().is_empty());
}

#[tokio::test]
async fn bad_jobs_are_refused_with_the_reason() {
    let (_dir, host) = host();
    let tools = host.automation().tools();
    for (input, wanted) in [
        (
            json!({"name": "x", "task": "y", "trigger_type": "cron", "cron": "* * *"}),
            "five fields",
        ),
        (
            json!({"name": "x", "task": "y", "trigger_type": "interval", "interval": "10s"}),
            "at least",
        ),
        (
            json!({"name": "x", "task": "y", "trigger_type": "once", "run_at": "2001-01-01T00:00:00Z"}),
            "never fires",
        ),
        (
            json!({"name": "x", "task": "y", "trigger_type": "interval", "interval": "1h", "mode": "root"}),
            "not a mode",
        ),
        (
            json!({"name": "x", "task": "y", "trigger_type": "interval", "interval": "1h", "model": "glm"}),
            "provider:model",
        ),
        (
            json!({"task": "y", "trigger_type": "interval", "interval": "1h"}),
            "`name` is required",
        ),
    ] {
        let (error, text) = call(&tools, "schedule_job", input).await;
        assert!(error && text.contains(wanted), "{wanted}: {text}");
    }
    assert!(host.automation().jobs().is_empty());
}

#[tokio::test]
async fn jobs_survive_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    {
        let host = Host::open(&data).unwrap();
        let tools = host.automation().tools();
        let (error, text) = call(
            &tools,
            "schedule_job",
            json!({"name": "Weekly", "task": "t", "trigger_type": "interval", "interval": "1d"}),
        )
        .await;
        assert!(!error, "{text}");
    }
    let host = Host::open(&data).unwrap();
    let jobs = host.automation().jobs();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].name, "Weekly");
}

#[tokio::test]
async fn the_scheduler_starts_a_run_now_and_leaves_the_job_sound_when_it_fails() {
    let (_dir, host) = host();
    let tools = host.automation().tools();
    let (_, _) = call(
        &tools,
        "schedule_job",
        json!({"name": "Probe", "task": "Say hi", "trigger_type": "interval", "interval": "1d", "max_runs": 1}),
    )
    .await;
    let id = host.automation().jobs()[0].id.clone();
    let stop = CancellationToken::new();
    let scheduler = tokio::spawn(Arc::clone(&host).run_automation(stop.clone()));
    assert!(!call(&tools, "run_job_now", json!({"job_id": id})).await.0);

    let mut ended = None;
    for _ in 0..100 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        if let Some(run) = host
            .automation()
            .runs(&id)
            .into_iter()
            .find(|r| r.status != RunStatus::Running)
        {
            ended = Some(run);
            break;
        }
    }
    stop.cancel();
    drop(scheduler);
    let run = ended.expect("the run ended");
    assert_eq!(run.status, RunStatus::Error, "no model is chosen: {run:?}");
    let job = host.automation().job(&id).unwrap();
    assert_eq!((job.run_count, job.last_status.as_deref()), (1, Some("error")));
    assert_eq!(job.status, JobStatus::Done, "max_runs of 1 is spent");
    assert!(!job.run_requested);
}
