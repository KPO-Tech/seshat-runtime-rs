//! The rules of a playbook, its checkpoints on disk and its journal of effects.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use seshat_agent_graph::checkpoint::{Checkpoint, CheckpointStore};
use seshat_agent_playbooks::{Begin, FileCheckpoints, Journal, Playbook, PlaybookError, Playbooks, Step, StepKind};

fn role(id: &str, role: &str) -> Step {
    Step {
        id: id.into(),
        kind: StepKind::Role {
            role: role.into(),
            instruction: "Do it.".into(),
            once: false,
        },
    }
}

fn gate(id: &str, back_to: Option<&str>) -> Step {
    Step {
        id: id.into(),
        kind: StepKind::Gate {
            question: "Good?".into(),
            back_to: back_to.map(Into::into),
            rounds: 2,
        },
    }
}

fn book(steps: Vec<Step>) -> Playbook {
    Playbook {
        id: "ship".into(),
        name: "Ship".into(),
        description: String::new(),
        steps,
    }
}

#[test]
fn a_playbook_is_checked_before_it_is_kept() {
    assert!(
        book(vec![role("write", "dev"), gate("ok", Some("write"))])
            .check()
            .is_ok()
    );
    assert!(matches!(book(vec![]).check(), Err(PlaybookError::Invalid(_))));
    assert!(matches!(
        book(vec![role("a", "dev"), role("a", "qa")]).check(),
        Err(PlaybookError::Invalid(_))
    ));
    // A gate goes back to an earlier step only.
    assert!(
        book(vec![gate("ok", Some("write")), role("write", "dev")])
            .check()
            .is_err()
    );
    assert!(
        book(vec![role("write", "dev"), gate("ok", Some("ghost"))])
            .check()
            .is_err()
    );
    assert!(matches!(
        book(vec![role("Bad Id", "dev")]).check(),
        Err(PlaybookError::Name(_))
    ));
    let mut long = role("write", "dev");
    long.kind = StepKind::Role {
        role: "dev".into(),
        instruction: "x".repeat(2_001),
        once: false,
    };
    assert!(book(vec![long]).check().is_err());
    assert_eq!(
        book(vec![role("a", "dev"), role("b", "dev"), role("c", "qa")]).roles(),
        ["dev", "qa"]
    );
}

#[test]
fn playbooks_are_kept_by_team_and_a_name_cannot_leave_the_folder() {
    let dir = tempfile::tempdir().unwrap();
    let store = Playbooks::new(dir.path().join("playbooks"));
    let playbook = book(vec![role("write", "dev"), gate("ok", Some("write"))]);
    store.put("crew", &playbook).unwrap();
    assert_eq!(store.get("crew", "ship").unwrap(), playbook);
    assert_eq!(store.list("crew").unwrap().len(), 1);
    assert!(store.list("other").unwrap().is_empty());
    assert!(matches!(store.get("crew", "nope"), Err(PlaybookError::Unknown(_))));
    assert!(matches!(store.get("../x", "ship"), Err(PlaybookError::Name(_))));
    assert!(store.remove("crew", "ship").unwrap());
    assert!(!store.remove("crew", "ship").unwrap());
}

#[tokio::test]
async fn checkpoints_on_disk_survive_a_new_store() {
    let dir = tempfile::tempdir().unwrap();
    let first = FileCheckpoints::new(dir.path().join("cp"));
    let checkpoint = Checkpoint::new(serde_json::json!({"n": 1}), "review", 2, vec!["write".into()]);
    first.save("run1", &checkpoint).await.unwrap();
    let again = FileCheckpoints::new(dir.path().join("cp"));
    assert_eq!(again.load("run1").await.unwrap(), Some(checkpoint));
    assert_eq!(again.load("run2").await.unwrap(), None);
    assert!(again.load("../x").await.is_err());
    assert!(again.delete("run1").await.unwrap());
    assert!(!again.delete("run1").await.unwrap());
}

#[test]
fn an_effect_is_done_once_and_one_cut_in_the_middle_is_not_repeated() {
    let dir = tempfile::tempdir().unwrap();
    let journal = Journal::new(dir.path().join("run1.effects.jsonl"));
    assert_eq!(journal.begin("commit:1", 1).unwrap(), Begin::Fresh);
    // The process ended before it was written down that it ended: not known whether it took effect.
    let after_a_crash = Journal::new(dir.path().join("run1.effects.jsonl"));
    assert_eq!(after_a_crash.begin("commit:1", 2).unwrap(), Begin::Uncertain);
    // Another effect is its own.
    assert_eq!(after_a_crash.begin("push:1", 2).unwrap(), Begin::Fresh);
    after_a_crash.end("push:1", "pushed abc", 3).unwrap();
    assert_eq!(
        after_a_crash.begin("push:1", 4).unwrap(),
        Begin::Done("pushed abc".into())
    );
    // The person decided to redo the uncertain one: it is fresh again, and the other is untouched.
    after_a_crash.forget("commit:1").unwrap();
    assert_eq!(after_a_crash.begin("commit:1", 5).unwrap(), Begin::Fresh);
    assert_eq!(
        after_a_crash.begin("push:1", 6).unwrap(),
        Begin::Done("pushed abc".into())
    );
}
