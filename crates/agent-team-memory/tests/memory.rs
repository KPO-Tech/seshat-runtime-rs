//! The memory of a team (29.3b): what a role keeps to itself, what the team shares, and the limits that keep it small.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use seshat_agent_team_memory::{Access, Limits, MemoryError, PERSON, TeamMemory, Write};

fn roster() -> Vec<String> {
    ["lead", "dev", "qa"].map(String::from).to_vec()
}

fn private(text: &str) -> Write<'_> {
    Write {
        access: Access::Private,
        key: None,
        text,
    }
}

fn shared(text: &str) -> Write<'_> {
    Write {
        access: Access::Team,
        key: None,
        text,
    }
}

fn memory(dir: &tempfile::TempDir, limits: Limits) -> TeamMemory {
    TeamMemory::new(dir.path().join("team-memory"), limits)
}

#[test]
fn a_private_entry_is_read_by_its_role_only_and_a_shared_one_by_all() {
    let dir = tempfile::tempdir().unwrap();
    let mem = memory(&dir, Limits::default());
    mem.save("crew", &roster(), "dev", &private("My API key is in the vault."), 1)
        .unwrap();
    mem.save("crew", &roster(), "dev", &shared("We use tabs."), 2).unwrap();
    mem.save("crew", &roster(), "qa", &private("The login test is flaky."), 3)
        .unwrap();

    let texts = |role: &str| -> Vec<String> {
        mem.readable("crew", role)
            .unwrap()
            .into_iter()
            .map(|entry| entry.text)
            .collect()
    };
    assert_eq!(texts("dev"), ["My API key is in the vault.", "We use tabs."]);
    assert_eq!(texts("qa"), ["We use tabs.", "The login test is flaky."]);
    assert_eq!(texts("lead"), ["We use tabs."]);
    // Neither a search nor the name of another role gives a private entry away.
    assert!(mem.search("crew", "qa", "vault").unwrap().is_empty());
    assert_eq!(mem.search("crew", "dev", "vault").unwrap().len(), 1);
    // The person's audit sees them all, with who wrote each.
    let all = mem.audit("crew").unwrap();
    assert_eq!(all.len(), 3);
    assert!(all.iter().any(|e| e.author == "dev" && e.access == Access::Private));
}

#[test]
fn an_entry_says_who_wrote_it_and_when_and_is_framed_as_data() {
    let dir = tempfile::tempdir().unwrap();
    let mem = memory(&dir, Limits::default());
    let entry = mem
        .save("crew", &roster(), "dev", &shared("Deploys go out on Friday."), 42)
        .unwrap();
    assert_eq!(
        (entry.author.as_str(), entry.at, entry.access),
        ("dev", 42, Access::Team)
    );
    let shown = entry.framing();
    assert!(
        shown.contains("the team's shared memory, written by the role `dev` at 42"),
        "{shown}"
    );
    let person = mem
        .save("crew", &roster(), PERSON, &shared("Budget is fixed."), 43)
        .unwrap();
    assert!(person.framing().contains("written by the person"));
}

#[test]
fn only_members_write_and_a_name_cannot_reach_another_folder() {
    let dir = tempfile::tempdir().unwrap();
    let mem = memory(&dir, Limits::default());
    assert_eq!(
        mem.save("crew", &roster(), "mallory", &shared("x"), 1),
        Err(MemoryError::UnknownRole("mallory".into()))
    );
    assert_eq!(
        mem.save("crew", &roster(), "dev", &shared("  "), 1),
        Err(MemoryError::Empty)
    );
    assert!(matches!(
        mem.save("../crew", &roster(), "dev", &shared("x"), 1),
        Err(MemoryError::Name(_))
    ));
    let bad_key = Write {
        access: Access::Team,
        key: Some("a b"),
        text: "x",
    };
    assert!(matches!(
        mem.save("crew", &roster(), "dev", &bad_key, 1),
        Err(MemoryError::Name(_))
    ));
}

#[test]
fn the_size_caps_hold_and_forgetting_makes_room() {
    let dir = tempfile::tempdir().unwrap();
    let limits = Limits {
        max_text: 10,
        max_private: 2,
        max_shared: 2,
        max_shared_chars: 14,
    };
    let mem = memory(&dir, limits);
    assert_eq!(
        mem.save("crew", &roster(), "dev", &private("twelve chars"), 1),
        Err(MemoryError::TooLong { max: 10, len: 12 })
    );
    mem.save("crew", &roster(), "dev", &private("one"), 1).unwrap();
    let second = mem.save("crew", &roster(), "dev", &private("two"), 2).unwrap();
    assert_eq!(
        mem.save("crew", &roster(), "dev", &private("three"), 3),
        Err(MemoryError::PrivateFull("dev".into()))
    );
    // The cap is each role's own: another role still has room.
    assert!(mem.save("crew", &roster(), "qa", &private("three"), 3).is_ok());
    mem.forget("crew", "dev", &second.id, 4).unwrap();
    assert!(mem.save("crew", &roster(), "dev", &private("three"), 5).is_ok());

    // The shared memory has a count and a size.
    mem.save("crew", &roster(), "dev", &shared("123456789"), 6).unwrap();
    assert_eq!(
        mem.save("crew", &roster(), "qa", &shared("123456"), 7),
        Err(MemoryError::SharedFull {
            max: "14 characters".into()
        })
    );
    mem.save("crew", &roster(), "qa", &shared("12345"), 7).unwrap();
    assert_eq!(
        mem.save("crew", &roster(), "lead", &shared("1"), 8),
        Err(MemoryError::SharedFull {
            max: "2 entries".into()
        })
    );
}

#[test]
fn a_key_replaces_the_entry_and_a_role_forgets_only_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let mem = memory(&dir, Limits::default());
    let keyed = |text| Write {
        access: Access::Team,
        key: Some("deploy-day"),
        text,
    };
    let first = mem.save("crew", &roster(), "dev", &keyed("Friday"), 1).unwrap();
    let second = mem.save("crew", &roster(), "dev", &keyed("Thursday"), 2).unwrap();
    let live = mem.readable("crew", "lead").unwrap();
    assert_eq!(live.len(), 1);
    assert_eq!(live[0].text, "Thursday");
    assert_ne!(first.id, second.id);
    // Another role's entry is not its to forget; the person may.
    assert_eq!(
        mem.forget("crew", "qa", &second.id, 3),
        Err(MemoryError::NoSuchEntry(second.id.clone()))
    );
    mem.forget("crew", "dev", &second.id, 3).unwrap();
    assert!(mem.readable("crew", "lead").unwrap().is_empty());
    let kept = mem.save("crew", &roster(), "dev", &shared("Keep"), 4).unwrap();
    mem.forget_any("crew", &kept.id, 5).unwrap();
    assert!(mem.audit("crew").unwrap().is_empty());
    assert!(mem.forget_any("crew", "e999", 6).is_err());
}

#[test]
fn the_file_is_kept_across_a_restart_and_only_ever_added_to() {
    let dir = tempfile::tempdir().unwrap();
    let kept;
    {
        let mem = memory(&dir, Limits::default());
        kept = mem.save("crew", &roster(), "dev", &private("remember me"), 1).unwrap();
        let gone = mem.save("crew", &roster(), "dev", &shared("old"), 2).unwrap();
        mem.forget("crew", "dev", &gone.id, 3).unwrap();
    }
    let path = dir.path().join("team-memory").join("crew.jsonl");
    let before = std::fs::read_to_string(&path).unwrap();
    let mem = memory(&dir, Limits::default());
    assert_eq!(mem.audit("crew").unwrap(), [kept]);
    let next = mem.save("crew", &roster(), "dev", &shared("new"), 4).unwrap();
    assert_eq!(next.id, "e3", "ids go on where they stopped");
    assert!(std::fs::read_to_string(&path).unwrap().starts_with(&before));
}
