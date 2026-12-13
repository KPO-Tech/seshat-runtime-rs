//! The wake-up queue (29.3c): one wake-up per role, a cap with fairness, recovery after a crash, bounded retries.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use seshat_agent_wakeup::{Config, Failed, QueueError, State, Wakeups};

fn open(dir: &tempfile::TempDir, config: Config) -> Wakeups {
    Wakeups::open(dir.path().join("wakeups.json"), config).unwrap()
}

fn roles(claimed: &[seshat_agent_wakeup::Wake]) -> Vec<String> {
    claimed.iter().map(|w| format!("{}/{}", w.team, w.role)).collect()
}

#[test]
fn a_flood_of_messages_for_one_role_is_one_wake_up() {
    let dir = tempfile::tempdir().unwrap();
    let queue = open(&dir, Config::default());
    let first = queue.enqueue("crew", "dev", "s1", "a message", 10).unwrap();
    for second in 11..60 {
        assert_eq!(queue.enqueue("crew", "dev", "s1", "a message", second).unwrap(), first);
    }
    assert_eq!(queue.list().len(), 1);
}

#[test]
fn a_role_never_has_two_turns_and_what_arrives_during_one_runs_after_it() {
    let dir = tempfile::tempdir().unwrap();
    let queue = open(&dir, Config::default());
    queue.enqueue("crew", "dev", "s1", "first", 1).unwrap();
    let (claimed, _) = queue.claim(1).unwrap();
    assert_eq!(roles(&claimed), ["crew/dev"]);
    // Another message arrives while the turn runs: nothing more to claim, but it is remembered.
    queue.enqueue("crew", "dev", "s1", "second", 2).unwrap();
    assert!(queue.claim(2).unwrap().0.is_empty());
    queue.done(claimed[0].id, 3).unwrap();
    let (again, _) = queue.claim(3).unwrap();
    assert_eq!(roles(&again), ["crew/dev"]);
    queue.done(again[0].id, 4).unwrap();
    assert!(queue.list().is_empty(), "nothing arrived during the second turn");
}

#[test]
fn sessions_run_up_to_the_cap_and_the_rest_wait() {
    let dir = tempfile::tempdir().unwrap();
    let queue = open(
        &dir,
        Config {
            max_running: 2,
            ..Config::default()
        },
    );
    for role in ["a", "b", "c", "d"] {
        queue.enqueue("crew", role, "s", "go", 1).unwrap();
    }
    let (first, _) = queue.claim(1).unwrap();
    assert_eq!(roles(&first), ["crew/a", "crew/b"]);
    assert!(queue.claim(1).unwrap().0.is_empty(), "the cap holds while two run");
    queue.done(first[0].id, 2).unwrap();
    assert_eq!(roles(&queue.claim(2).unwrap().0), ["crew/c"]);
}

#[test]
fn a_busy_team_does_not_keep_the_others_waiting() {
    let dir = tempfile::tempdir().unwrap();
    let queue = open(
        &dir,
        Config {
            max_running: 2,
            ..Config::default()
        },
    );
    for role in ["a", "b", "c", "d"] {
        queue.enqueue("busy", role, "s", "go", 1).unwrap();
    }
    queue.enqueue("quiet", "x", "s", "go", 2).unwrap();
    // The quiet team's one wake-up, asked for last, is not behind the busy team's four.
    let (claimed, _) = queue.claim(2).unwrap();
    let mut names = roles(&claimed);
    names.sort();
    assert_eq!(names, ["busy/a", "quiet/x"]);
    // Then the teams alternate: the team served last goes after the other.
    queue.done(claimed[0].id, 3).unwrap();
    queue.done(claimed[1].id, 3).unwrap();
    queue.enqueue("quiet", "y", "s", "go", 3).unwrap();
    let (next, _) = queue.claim(3).unwrap();
    let mut names = roles(&next);
    names.sort();
    assert_eq!(names, ["busy/b", "quiet/y"]);
}

#[test]
fn too_many_waiting_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let queue = open(
        &dir,
        Config {
            max_waiting: 2,
            ..Config::default()
        },
    );
    queue.enqueue("crew", "a", "s", "go", 1).unwrap();
    queue.enqueue("crew", "b", "s", "go", 1).unwrap();
    assert_eq!(
        queue.enqueue("crew", "c", "s", "go", 1),
        Err(QueueError::Full { max: 2 })
    );
    // One already waiting is still the same one.
    assert!(queue.enqueue("crew", "a", "s", "again", 2).is_ok());
}

#[test]
fn a_wake_up_left_running_by_a_crash_goes_back_to_waiting_and_a_poison_one_gives_up() {
    let dir = tempfile::tempdir().unwrap();
    let config = Config {
        max_attempts: 2,
        ..Config::default()
    };
    {
        let queue = open(&dir, config);
        queue.enqueue("crew", "dev", "s1", "go", 1).unwrap();
        assert_eq!(queue.claim(1).unwrap().0.len(), 1);
        // The host stops here, with the turn running.
    }
    let queue = open(&dir, config);
    let listed = queue.list();
    assert_eq!((listed[0].state, listed[0].attempts), (State::Waiting, 1));
    assert!(listed[0].last_error.as_deref().unwrap().contains("stopped"));
    assert_eq!(queue.claim(2).unwrap().0.len(), 1);
    // It brings the host down again: the next start finds it used up and hands it back instead of running it.
    drop(queue);
    let queue = open(&dir, config);
    let (claimed, spent) = queue.claim(3).unwrap();
    assert!(claimed.is_empty());
    assert_eq!(roles(&spent), ["crew/dev"]);
    assert!(queue.list().is_empty());
}

#[test]
fn a_failed_wake_up_waits_longer_each_time_then_gives_up_with_a_report() {
    let dir = tempfile::tempdir().unwrap();
    let queue = open(
        &dir,
        Config {
            max_attempts: 3,
            backoff_secs: 30,
            ..Config::default()
        },
    );
    queue.enqueue("crew", "dev", "s1", "go", 100).unwrap();
    let id = queue.claim(100).unwrap().0[0].id;
    assert_eq!(
        queue.failed(id, "model down", 100).unwrap(),
        Some(Failed::Retry { at: 130 })
    );
    assert!(queue.claim(129).unwrap().0.is_empty(), "not before its time");
    assert_eq!(queue.claim(130).unwrap().0.len(), 1);
    assert_eq!(
        queue.failed(id, "model down", 130).unwrap(),
        Some(Failed::Retry { at: 190 }),
        "twice as long the second time"
    );
    assert_eq!(queue.claim(190).unwrap().0.len(), 1);
    let Some(Failed::GaveUp(wake)) = queue.failed(id, "model down", 190).unwrap() else {
        panic!("it should have given up");
    };
    assert_eq!((wake.attempts, wake.last_error.as_deref()), (3, Some("model down")));
    assert!(queue.list().is_empty());
    assert_eq!(queue.failed(id, "again", 200).unwrap(), None);
}
