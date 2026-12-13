//! Long jobs (14.10d1): progress, success and failure, one active task per kind and subject, a queue behind the
//! running ones, cancel, forgetting, and what a restart finds.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::Duration;

use seshat_host::{RUNNING, TaskInfo, TaskJob, TaskReporter, TaskStatus, Tasks};
use tokio::sync::oneshot;

/// A job that says where it is, then waits for `go` (or its cancel) and ends as `go` says.
fn job(go: oneshot::Receiver<Result<(), String>>) -> TaskJob {
    Box::new(move |report: TaskReporter| {
        Box::pin(async move {
            report.step(1, 2, "download");
            report.detail("Receiving objects: 45%");
            report.log("line one\n");
            tokio::select! {
                () = report.cancelled().cancelled() => Err("stopped".to_owned()),
                answer = go => answer.unwrap_or(Ok(())),
            }
        })
    })
}

async fn settled(tasks: &Tasks, id: &str) -> TaskInfo {
    for _ in 0..200 {
        let task = tasks.get(id).unwrap();
        if !task.status.is_active() {
            return task;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the task did not end")
}

async fn running(tasks: &Tasks, id: &str) -> TaskInfo {
    for _ in 0..200 {
        let task = tasks.get(id).unwrap();
        if task.step.is_some() {
            return task;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the task did not start")
}

#[tokio::test]
async fn a_task_says_where_it_is_then_how_it_ended() {
    let tasks = Tasks::in_memory();
    let (go, wait) = oneshot::channel();
    let (task, started) = tasks.start("skill.clone", "superpowers", "Download superpowers", job(wait));
    assert!(started);
    let seen = running(&tasks, &task.id).await;
    assert_eq!(seen.status, TaskStatus::Running);
    assert_eq!(
        (seen.step.as_deref(), seen.step_index, seen.step_count),
        (Some("download"), Some(1), Some(2))
    );
    assert_eq!(seen.detail.as_deref(), Some("Receiving objects: 45%"));
    assert_eq!(seen.log, ["line one"]);
    go.send(Ok(())).unwrap();
    let done = settled(&tasks, &task.id).await;
    assert_eq!(done.status, TaskStatus::Succeeded);
    assert!(done.ended_at.is_some() && done.detail.is_none());

    let (go, wait) = oneshot::channel();
    let (failing, _) = tasks.start("skill.clone", "other", "Download other", job(wait));
    go.send(Err("the network is down".to_owned())).unwrap();
    let failed = settled(&tasks, &failing.id).await;
    assert_eq!(
        (failed.status, failed.error.as_deref()),
        (TaskStatus::Failed, Some("the network is down"))
    );
    assert_eq!(tasks.list()[0].id, failing.id, "the most recent first");
}

#[tokio::test]
async fn one_active_task_per_kind_and_subject_and_a_queue_behind_the_running_ones() {
    let tasks = Tasks::in_memory();
    let mut gates = Vec::new();
    let mut ids = Vec::new();
    for n in 0..=RUNNING {
        let (go, wait) = oneshot::channel();
        gates.push(go);
        ids.push(
            tasks
                .start("skill.clone", &format!("repo-{n}"), "Download", job(wait))
                .0
                .id,
        );
    }
    let (again, started) = tasks.start("skill.clone", "repo-0", "Download", job(oneshot::channel().1));
    assert!(!started, "the one still active is returned");
    assert_eq!(again.id, ids[0]);

    running(&tasks, &ids[0]).await;
    assert_eq!(
        tasks.get(&ids[RUNNING]).unwrap().status,
        TaskStatus::Queued,
        "{RUNNING} run at once"
    );
    gates.remove(0).send(Ok(())).unwrap();
    settled(&tasks, &ids[0]).await;
    running(&tasks, &ids[RUNNING]).await;
    for gate in gates {
        let _ = gate.send(Ok(()));
    }
}

#[tokio::test]
async fn cancel_stops_a_running_task_and_a_waiting_one_at_once_and_only_a_finished_task_is_forgotten() {
    let tasks = Tasks::in_memory();
    let mut gates = Vec::new();
    let mut ids = Vec::new();
    for n in 0..=RUNNING {
        let (go, wait) = oneshot::channel();
        gates.push(go);
        ids.push(
            tasks
                .start("skill.environment", &format!("repo-{n}"), "Prepare", job(wait))
                .0
                .id,
        );
    }
    let waiting = tasks.cancel(&ids[RUNNING]).unwrap();
    assert_eq!(waiting.status, TaskStatus::Cancelled, "a waiting task is over at once");

    running(&tasks, &ids[0]).await;
    assert!(!tasks.forget(&ids[0]), "still running");
    tasks.cancel(&ids[0]).unwrap();
    assert_eq!(settled(&tasks, &ids[0]).await.status, TaskStatus::Cancelled);
    assert!(tasks.forget(&ids[0]));
    assert!(tasks.get(&ids[0]).is_none());
    assert!(tasks.cancel("no-such-task").is_none());
    for gate in gates {
        let _ = gate.send(Ok(()));
    }
}

#[tokio::test]
async fn a_task_still_active_when_the_app_stopped_is_interrupted_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("tasks.json");
    let tasks = Tasks::open(file.clone());
    let (_go, wait) = oneshot::channel();
    let (task, _) = tasks.start("skill.clone", "superpowers", "Download superpowers", job(wait));
    running(&tasks, &task.id).await;
    let (done, wait) = oneshot::channel();
    let (finished, _) = tasks.start("skill.clone", "other", "Download other", job(wait));
    done.send(Ok(())).unwrap();
    settled(&tasks, &finished.id).await;

    // The app stops: what a new start finds in the file.
    let reopened = Tasks::open(file);
    let cut = reopened.get(&task.id).unwrap();
    assert_eq!(cut.status, TaskStatus::Interrupted);
    assert!(cut.error.is_some() && cut.ended_at.is_some());
    assert_eq!(reopened.get(&finished.id).unwrap().status, TaskStatus::Succeeded);
    assert_eq!(cut.step.as_deref(), Some("download"), "where it was is kept");
}
