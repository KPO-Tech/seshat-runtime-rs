//! A project's board (26.1), through the host: cards added, changed, moved and removed, each column in its order, two
//! writers at once, a host opened again, a board that cannot be read, and a project removed; and its milestones (26.6).
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::sync::Arc;

use seshat_core_types::ErrorKind;
use seshat_host::{Card, CardChange, Column, Host, MilestoneChange, Mover, NewCard, NewMilestone, ProjectRemoval};

struct World {
    dir: tempfile::TempDir,
    host: Host,
    project: String,
}

impl World {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let host = Host::open(dir.path().join("data")).unwrap();
        let folder = dir.path().join("work");
        std::fs::create_dir(&folder).unwrap();
        let project = host.projects().add("work", &folder).unwrap().id;
        Self { dir, host, project }
    }

    fn add(&self, title: &str, column: Column) -> Card {
        let card = NewCard {
            title: title.to_owned(),
            column,
            ..NewCard::default()
        };
        self.host.boards().add(&self.project, card, Mover::Person).unwrap()
    }

    /// The board as `column title` rows, in the order shown.
    fn shown(&self) -> Vec<String> {
        self.host
            .boards()
            .cards(&self.project)
            .unwrap()
            .iter()
            .map(|card| format!("{:?} {}", card.column, card.title))
            .collect()
    }

    fn place(&self, card: &Card, column: Column, place: Option<usize>) -> Card {
        self.host
            .boards()
            .move_card(&self.project, &card.id, column, place, Mover::Agent)
            .unwrap()
            .unwrap()
    }

    fn file(&self) -> PathBuf {
        self.dir
            .path()
            .join("data")
            .join("boards")
            .join(format!("{}.json", self.project))
    }
}

#[test]
fn cards_are_shown_column_by_column_each_in_the_order_they_were_put() {
    let world = World::new();
    assert!(world.shown().is_empty());
    assert!(!world.file().exists(), "an empty board writes nothing");

    let done = world.add("shipped", Column::Done);
    let first = world.add("first", Column::Todo);
    let second = world.add("second", Column::Todo);
    let third = world.add("third", Column::Todo);
    assert_eq!(
        world.shown(),
        ["Todo first", "Todo second", "Todo third", "Done shipped"]
    );

    // Within a column: to the top, then between two, then past the end.
    world.place(&third, Column::Todo, Some(0));
    assert_eq!(world.shown()[..3], ["Todo third", "Todo first", "Todo second"]);
    world.place(&third, Column::Todo, Some(1));
    assert_eq!(world.shown()[..3], ["Todo first", "Todo third", "Todo second"]);
    world.place(&first, Column::Todo, Some(99));
    assert_eq!(world.shown()[..3], ["Todo third", "Todo second", "Todo first"]);

    // Across: into an empty column, then above one card of another.
    world.place(&second, Column::Doing, Some(3));
    world.place(&first, Column::Done, Some(0));
    world.place(&third, Column::Checking, None);
    assert_eq!(
        world.shown(),
        ["Doing second", "Checking third", "Done first", "Done shipped"]
    );
    world.place(&done, Column::Doing, None);
    assert_eq!(world.shown()[..2], ["Doing second", "Doing shipped"]);
}

#[test]
fn a_move_to_another_column_is_kept_with_who_made_it() {
    let world = World::new();
    let card = world.add("part", Column::Todo);
    assert_eq!(card.moves.len(), 1);
    assert_eq!(
        (card.moves[0].from, card.moves[0].to, card.moves[0].by),
        (None, Column::Todo, Mover::Person)
    );

    // A change of place alone is no move.
    let card = world.place(&card, Column::Todo, Some(0));
    assert_eq!(card.moves.len(), 1);
    let card = world.place(&card, Column::Doing, None);
    assert_eq!(
        (card.moves[1].from, card.moves[1].to, card.moves[1].by),
        (Some(Column::Todo), Column::Doing, Mover::Agent)
    );

    // The latest fifty are kept.
    let mut card = card;
    for n in 0..60 {
        let to = if n % 2 == 0 { Column::Checking } else { Column::Doing };
        card = world.place(&card, to, None);
    }
    assert_eq!(card.moves.len(), 50);
    assert_eq!(card.moves.last().unwrap().to, Column::Doing);
    assert!(
        card.moves.iter().all(|kept| kept.from.is_some()),
        "the oldest went first"
    );
}

#[test]
fn a_card_is_changed_as_a_whole_or_not_at_all() {
    let world = World::new();
    let new = NewCard {
        title: "  the idea  ".to_owned(),
        text: "Clarify it.\n\nDone when written down.\n\n".to_owned(),
        link: " https://example.test/issues/1 ".to_owned(),
        ..NewCard::default()
    };
    let card = world.host.boards().add(&world.project, new, Mover::Person).unwrap();
    assert_eq!(card.title, "the idea");
    assert_eq!(card.text, "Clarify it.\n\nDone when written down.");
    assert_eq!(card.link.as_deref(), Some("https://example.test/issues/1"));

    let change = |change: CardChange| world.host.boards().change(&world.project, &card.id, change);
    let renamed = change(CardChange {
        title: Some("the study".to_owned()),
        ..CardChange::default()
    })
    .unwrap()
    .unwrap();
    assert_eq!(
        (renamed.title.as_str(), renamed.text.as_str(), renamed.link.is_some()),
        ("the study", card.text.as_str(), true),
        "what is left out stays"
    );
    let emptied = change(CardChange {
        text: Some(String::new()),
        link: Some(String::new()),
        ..CardChange::default()
    })
    .unwrap()
    .unwrap();
    assert!(emptied.text.is_empty() && emptied.link.is_none());

    // One field refused, nothing of the change is applied.
    let refused = change(CardChange {
        title: Some("new".to_owned()),
        link: Some("javascript:alert(1)".to_owned()),
        ..CardChange::default()
    })
    .unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::InvalidInput);
    assert_eq!(world.shown(), ["Todo the study"]);

    let boards = world.host.boards();
    assert!(
        boards
            .change(&world.project, "card-none", CardChange::default())
            .unwrap()
            .is_none()
    );
    assert!(
        boards
            .move_card(&world.project, "card-none", Column::Done, None, Mover::Person)
            .unwrap()
            .is_none()
    );
    assert!(!boards.remove(&world.project, "card-none").unwrap());
    assert!(boards.remove(&world.project, &card.id).unwrap());
    assert!(world.shown().is_empty());
}

#[test]
fn what_a_card_may_hold_is_bounded() {
    let world = World::new();
    let add = |title: &str, text: &str, link: &str| {
        let card = NewCard {
            title: title.to_owned(),
            text: text.to_owned(),
            link: link.to_owned(),
            ..NewCard::default()
        };
        world.host.boards().add(&world.project, card, Mover::Person)
    };
    // At the limits: taken, whatever the bytes of a character.
    let long_link = format!("https://{}", "a".repeat(2_000 - 8));
    add(&"é".repeat(200), &"é".repeat(20_000), &long_link).unwrap();
    add("plain", "", "HTTP://Example.test").unwrap();

    let too_long_link = format!("{long_link}a");
    for (title, text, link) in [
        ("   ", "", ""),
        (&*"é".repeat(201), "", ""),
        ("two\nlines", "", ""),
        ("t", &*"é".repeat(20_001), ""),
        ("t", "", &*too_long_link),
        ("t", "", "file:///C:/secret"),
        ("t", "", "https://"),
        ("t", "", "example.test"),
        ("t", "", "https://a b"),
    ] {
        let refused = add(title, text, link).unwrap_err();
        assert_eq!(refused.kind(), ErrorKind::InvalidInput, "{title:.20} {link:.30}");
    }
    assert_eq!(world.shown().len(), 2);

    for n in 2..500 {
        add(&format!("card {n}"), "", "").unwrap();
    }
    let full = add("one more", "", "").unwrap_err();
    assert!(full.message().contains("at most 500 cards"), "{}", full.message());
}

#[test]
fn two_writers_at_once_lose_nothing_and_a_host_opened_again_reads_the_same() {
    let world = World::new();
    let World { dir, host, project } = world;
    let host = Arc::new(host);
    let writers: Vec<_> = [Mover::Person, Mover::Agent]
        .into_iter()
        .map(|by| {
            let (host, project) = (Arc::clone(&host), project.clone());
            std::thread::spawn(move || {
                for n in 0..40 {
                    let card = NewCard {
                        title: format!("{by:?} {n}"),
                        ..NewCard::default()
                    };
                    let card = host.boards().add(&project, card, by).unwrap();
                    host.boards()
                        .move_card(&project, &card.id, Column::Doing, Some(0), by)
                        .unwrap()
                        .unwrap();
                }
            })
        })
        .collect();
    for writer in writers {
        writer.join().unwrap();
    }
    let before = host.boards().cards(&project).unwrap();
    assert_eq!(before.len(), 80);
    assert!(
        before
            .iter()
            .all(|card| card.column == Column::Doing && card.moves.len() == 2)
    );

    drop(host);
    let host = Host::open(dir.path().join("data")).unwrap();
    assert_eq!(host.boards().cards(&project).unwrap(), before);
}

#[test]
fn a_board_that_cannot_be_read_is_said_and_never_written_over() {
    let world = World::new();
    world.add("kept", Column::Todo);
    std::fs::write(world.file(), "not a board").unwrap();
    let boards = world.host.boards();
    assert_eq!(boards.cards(&world.project).unwrap_err().kind(), ErrorKind::Storage);
    let card = NewCard {
        title: "new".to_owned(),
        ..NewCard::default()
    };
    assert!(boards.add(&world.project, card, Mover::Person).is_err());
    assert_eq!(std::fs::read_to_string(world.file()).unwrap(), "not a board");

    // An id never leaves the boards' folder.
    for name in ["../projects", "a/b", ""] {
        let refused = boards.cards(name).unwrap_err();
        assert_eq!(refused.kind(), ErrorKind::InvalidInput, "{name}");
        assert!(boards.forget(name).is_err(), "{name}");
    }
}

#[tokio::test]
async fn a_project_removed_takes_its_board_with_it() {
    let world = World::new();
    let other = world.dir.path().join("other");
    std::fs::create_dir(&other).unwrap();
    let other = world.host.projects().add("other", &other).unwrap().id;
    world.add("mine", Column::Todo);
    let theirs = NewCard {
        title: "theirs".to_owned(),
        ..NewCard::default()
    };
    world.host.boards().add(&other, theirs, Mover::Person).unwrap();
    assert!(world.file().is_file());

    assert_eq!(
        world.host.remove_project(&world.project).await.unwrap(),
        ProjectRemoval::Removed
    );
    assert!(!world.file().exists());
    assert_eq!(world.host.boards().cards(&other).unwrap().len(), 1, "the other's stays");
}

#[test]
fn milestones_are_kept_in_order_changed_reached_and_removed_with_their_cards_left_without_one() {
    let world = World::new();
    let boards = world.host.boards();
    let project = &world.project;
    assert!(boards.milestones(project).unwrap().is_empty());

    let idea = boards
        .add_milestone(
            project,
            NewMilestone {
                title: " An idea ".to_owned(),
                text: "Clear
"
                .to_owned(),
                ..NewMilestone::default()
            },
        )
        .unwrap();
    let version = boards
        .add_milestone(
            project,
            NewMilestone {
                title: "A first version".to_owned(),
                ..NewMilestone::default()
            },
        )
        .unwrap();
    let titles = |milestones: Vec<seshat_host::Milestone>| {
        milestones
            .into_iter()
            .map(|milestone| milestone.title)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        titles(boards.milestones(project).unwrap()),
        ["An idea", "A first version"]
    );
    assert_eq!((idea.text.as_str(), idea.reached_at), ("Clear", None));

    // A card takes a milestone when it is added or changed, and gives it up with an empty one.
    let card = |title: &str, milestone: &str| NewCard {
        title: title.to_owned(),
        milestone: milestone.to_owned(),
        ..NewCard::default()
    };
    let first = boards.add(project, card("first", &version.id), Mover::Person).unwrap();
    let second = boards.add(project, card("second", ""), Mover::Person).unwrap();
    assert_eq!(
        (first.milestone.as_deref(), second.milestone.clone()),
        (Some(version.id.as_str()), None)
    );
    let with = |milestone: &str| CardChange {
        milestone: Some(milestone.to_owned()),
        ..CardChange::default()
    };
    let changed = boards.change(project, &second.id, with(&idea.id)).unwrap().unwrap();
    assert_eq!(changed.milestone.as_deref(), Some(idea.id.as_str()));
    let not_renamed = boards
        .change(project, &second.id, CardChange::default())
        .unwrap()
        .unwrap();
    assert_eq!(
        not_renamed.milestone.as_deref(),
        Some(idea.id.as_str()),
        "left as it is"
    );
    assert_eq!(
        boards.change(project, &second.id, with("")).unwrap().unwrap().milestone,
        None
    );

    // A milestone there is not is refused, and refuses all of a change.
    let unknown = boards
        .add(project, card("lost", "milestone-none"), Mover::Person)
        .unwrap_err();
    assert_eq!(unknown.kind(), ErrorKind::InvalidInput);
    let both = CardChange {
        title: Some("renamed".to_owned()),
        milestone: Some("milestone-none".to_owned()),
        ..CardChange::default()
    };
    assert!(boards.change(project, &first.id, both).is_err());
    assert_eq!(world.shown(), ["Todo first", "Todo second"]);
    assert_eq!(boards.cards(project).unwrap()[0].title, "first");

    // A milestone removed leaves its cards, without it.
    assert!(boards.remove_milestone(project, &version.id).unwrap());
    assert!(!boards.remove_milestone(project, &version.id).unwrap());
    assert_eq!(titles(boards.milestones(project).unwrap()), ["An idea"]);
    assert_eq!(boards.cards(project).unwrap()[0].milestone, None);
    assert_eq!(boards.cards(project).unwrap().len(), 2);
}

#[test]
fn a_milestone_is_reached_with_its_date_kept_and_reopened() {
    let world = World::new();
    let boards = world.host.boards();
    let project = &world.project;
    let version = boards
        .add_milestone(
            project,
            NewMilestone {
                title: "A first version".to_owned(),
                ..NewMilestone::default()
            },
        )
        .unwrap();

    // Reached is said, kept with its date, and said again does not move the date.
    let reached = boards
        .change_milestone(
            project,
            &version.id,
            MilestoneChange {
                reached: Some(true),
                ..MilestoneChange::default()
            },
        )
        .unwrap()
        .unwrap();
    let date = reached.reached_at.expect("reached");
    // Dates are in seconds: said again later, it must still be the first.
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let again = boards
        .change_milestone(
            project,
            &version.id,
            MilestoneChange {
                reached: Some(true),
                title: Some("A version".to_owned()),
                ..MilestoneChange::default()
            },
        )
        .unwrap()
        .unwrap();
    assert_eq!((again.reached_at, again.title.as_str()), (Some(date), "A version"));
    let reopened = boards
        .change_milestone(
            project,
            &version.id,
            MilestoneChange {
                reached: Some(false),
                ..MilestoneChange::default()
            },
        )
        .unwrap()
        .unwrap();
    assert_eq!(reopened.reached_at, None);
    let refused = boards
        .change_milestone(
            project,
            &version.id,
            MilestoneChange {
                title: Some(" ".to_owned()),
                reached: Some(true),
                ..MilestoneChange::default()
            },
        )
        .unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::InvalidInput);
    assert_eq!(
        boards.milestones(project).unwrap()[0].reached_at,
        None,
        "a refused change changes nothing"
    );
    assert!(
        boards
            .change_milestone(project, "milestone-none", MilestoneChange::default())
            .unwrap()
            .is_none()
    );
}

#[test]
fn a_board_written_before_milestones_is_read_and_the_milestones_are_limited() {
    let world = World::new();
    world.add("old", Column::Todo);
    // A board as 26.1 wrote it, no `milestones` in it.
    let text = std::fs::read_to_string(world.file()).unwrap();
    let mut board: serde_json::Value = serde_json::from_str(&text).unwrap();
    board.as_object_mut().unwrap().remove("milestones");
    std::fs::write(world.file(), board.to_string()).unwrap();
    let boards = world.host.boards();
    assert!(boards.milestones(&world.project).unwrap().is_empty());
    assert_eq!(boards.cards(&world.project).unwrap().len(), 1);

    for n in 0..50 {
        boards
            .add_milestone(
                &world.project,
                NewMilestone {
                    title: format!("milestone {n}"),
                    ..NewMilestone::default()
                },
            )
            .unwrap();
    }
    let full = boards
        .add_milestone(
            &world.project,
            NewMilestone {
                title: "one too many".to_owned(),
                ..NewMilestone::default()
            },
        )
        .unwrap_err();
    assert_eq!(full.kind(), ErrorKind::InvalidInput);
    assert_eq!(boards.milestones(&world.project).unwrap().len(), 50);
}

#[test]
fn a_milestone_keeps_its_days_and_refuses_what_is_not_a_day_or_is_due_before_it_starts() {
    let world = World::new();
    let boards = world.host.boards();
    let project = &world.project;
    let day = |starts_on: &str, due_on: &str| NewMilestone {
        title: "A first version".to_owned(),
        starts_on: Some(starts_on.to_owned()),
        due_on: Some(due_on.to_owned()),
        ..NewMilestone::default()
    };

    // Days are kept as written, and a leap day is a day.
    let version = boards.add_milestone(project, day("2028-02-29", "2028-03-31")).unwrap();
    assert_eq!(
        (version.starts_on.as_deref(), version.due_on.as_deref()),
        (Some("2028-02-29"), Some("2028-03-31"))
    );
    // One day, begun and due together, is allowed; none at all too.
    boards.add_milestone(project, day("2026-12-06", "2026-12-06")).unwrap();
    let none = boards.add_milestone(project, day("", "  ")).unwrap();
    assert_eq!((none.starts_on, none.due_on), (None, None));

    for wrong in [
        "2026-02-29",
        "2026-13-01",
        "2026-00-10",
        "2026-04-31",
        "26-12-06",
        "2026/12/06",
        "2026-1-06",
        "soon",
        "2026-12-0a",
    ] {
        let refused = boards.add_milestone(project, day(wrong, "")).unwrap_err();
        assert_eq!(refused.kind(), ErrorKind::InvalidInput, "{wrong}");
    }
    let backwards = boards
        .add_milestone(project, day("2026-12-31", "2026-12-06"))
        .unwrap_err();
    assert_eq!(backwards.kind(), ErrorKind::InvalidInput);
    assert_eq!(
        boards.milestones(project).unwrap().len(),
        3,
        "a refused milestone is not added"
    );

    // A change leaves a day as it is when absent, clears it when empty, and weighs the new day against the kept one.
    let id = &version.id;
    let moved = boards
        .change_milestone(
            project,
            id,
            MilestoneChange {
                due_on: Some("2028-04-30".to_owned()),
                ..MilestoneChange::default()
            },
        )
        .unwrap()
        .unwrap();
    assert_eq!(
        (moved.starts_on.as_deref(), moved.due_on.as_deref()),
        (Some("2028-02-29"), Some("2028-04-30"))
    );
    let early = boards
        .change_milestone(
            project,
            id,
            MilestoneChange {
                due_on: Some("2028-01-01".to_owned()),
                title: Some("Renamed".to_owned()),
                ..MilestoneChange::default()
            },
        )
        .unwrap_err();
    assert_eq!(early.kind(), ErrorKind::InvalidInput);
    let late = boards
        .change_milestone(
            project,
            id,
            MilestoneChange {
                starts_on: Some("2028-05-01".to_owned()),
                ..MilestoneChange::default()
            },
        )
        .unwrap_err();
    assert_eq!(late.kind(), ErrorKind::InvalidInput);
    let kept = boards.milestones(project).unwrap().remove(0);
    assert_eq!(
        (kept.title.as_str(), kept.starts_on.as_deref(), kept.due_on.as_deref()),
        ("A first version", Some("2028-02-29"), Some("2028-04-30")),
        "a refused change changes nothing"
    );
    let cleared = boards
        .change_milestone(
            project,
            id,
            MilestoneChange {
                starts_on: Some(String::new()),
                ..MilestoneChange::default()
            },
        )
        .unwrap()
        .unwrap();
    assert_eq!(
        (cleared.starts_on, cleared.due_on.as_deref()),
        (None, Some("2028-04-30"))
    );
}

#[test]
fn a_board_written_before_dates_reads_with_none() {
    let world = World::new();
    let boards = world.host.boards();
    boards
        .add_milestone(
            &world.project,
            NewMilestone {
                title: "Old".to_owned(),
                ..NewMilestone::default()
            },
        )
        .unwrap();
    let text = std::fs::read_to_string(world.file()).unwrap();
    assert!(
        !text.contains("starts_on") && !text.contains("due_on"),
        "no day, nothing written"
    );
    let read = boards.milestones(&world.project).unwrap();
    assert_eq!((read[0].starts_on.clone(), read[0].due_on.clone()), (None, None));
}

#[test]
fn a_milestone_added_by_hand_says_so_a_caller_cannot_say_otherwise_and_an_old_board_says_nothing() {
    let world = World::new();
    let boards = world.host.boards();
    let mine = boards
        .add_milestone(
            &world.project,
            NewMilestone {
                title: "Mine".to_owned(),
                ..NewMilestone::default()
            },
        )
        .unwrap();
    assert_eq!(mine.created_by, Some(Mover::Person));
    // A request body naming `by` is not read.
    let claimed: NewMilestone = serde_json::from_str(r#"{"title": "Claimed", "by": "agent"}"#).unwrap();
    assert_eq!(claimed.by, None);
    let theirs = boards.add_milestone(&world.project, claimed).unwrap();
    assert_eq!(theirs.created_by, Some(Mover::Person));

    // A board written before this was kept says nothing of who made what.
    let text = std::fs::read_to_string(world.file()).unwrap();
    let mut board: serde_json::Value = serde_json::from_str(&text).unwrap();
    for milestone in board["milestones"].as_array_mut().unwrap() {
        milestone.as_object_mut().unwrap().remove("created_by");
    }
    std::fs::write(world.file(), board.to_string()).unwrap();
    assert!(
        boards
            .milestones(&world.project)
            .unwrap()
            .iter()
            .all(|m| m.created_by.is_none())
    );
}

#[test]
fn the_brief_is_written_whole_keeps_one_step_back_and_is_limited() {
    let world = World::new();
    let boards = world.host.boards();
    let project = &world.project;
    // Unwritten at first, and nothing is written for it.
    assert_eq!(boards.brief(project).unwrap().text, "");
    world.add("a card", Column::Todo);
    let text = std::fs::read_to_string(world.file()).unwrap();
    assert!(!text.contains("brief"), "an unwritten brief writes nothing");
    assert!(
        boards.restore_brief(project).unwrap().is_none(),
        "nothing to go back to"
    );

    let first = boards
        .set_brief(
            project,
            "For shops.  

",
            Mover::Person,
        )
        .unwrap();
    assert_eq!(
        (first.text.as_str(), first.previous.as_deref(), first.written_by),
        ("For shops.", Some(""), Some(Mover::Person))
    );
    // The same text again changes nothing, not even the step back.
    let same = boards.set_brief(project, "For shops.", Mover::Agent).unwrap();
    assert_eq!(same, first);
    let second = boards.set_brief(project, "For shops and bars.", Mover::Agent).unwrap();
    assert_eq!(
        (second.previous.as_deref(), second.written_by),
        (Some("For shops."), Some(Mover::Agent))
    );
    // One step back: the person takes it, and it is then gone.
    let back = boards.restore_brief(project).unwrap().unwrap();
    assert_eq!(
        (back.text.as_str(), back.previous.clone(), back.written_by),
        ("For shops.", None, Some(Mover::Person))
    );
    assert!(boards.restore_brief(project).unwrap().is_none());
    // The cards are untouched, and a card written at once leaves the brief as it is.
    assert_eq!(boards.cards(project).unwrap().len(), 1);

    let long = boards
        .set_brief(project, &"x".repeat(20_001), Mover::Person)
        .unwrap_err();
    assert_eq!(long.kind(), ErrorKind::InvalidInput);
    assert_eq!(
        boards.brief(project).unwrap().text,
        "For shops.",
        "a refused text changes nothing"
    );
    assert!(boards.set_brief(project, &"x".repeat(20_000), Mover::Person).is_ok());
}
