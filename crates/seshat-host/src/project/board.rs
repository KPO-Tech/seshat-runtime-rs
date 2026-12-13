//! A project's board (26.1): its parts as cards in four columns, each card staying in progress until it is really
//! finished, above the conversations. The person and the agents move them. Above the cards, the large steps of the
//! project as milestones (26.6): a card belongs to one of them, or to none.
//!
//! Boards are a platform seam, as projects are: [`Boards`] is what a shared board will give, [`LocalBoards`] keeps one
//! file for each project in the app's data. Nothing is written in a project's folder. Every change is one operation
//! applied under a lock, so that two writers at once lose nothing.

use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};

use crate::util::{invalid, new_id, now, safe_component, storage, write_atomic};

/// The most characters of a card's title, of its text and of its link.
const TITLE_CHARS: usize = 200;
const TEXT_CHARS: usize = 20_000;
const LINK_CHARS: usize = 2_000;
/// The most cards of a board, and the most milestones.
const CARDS: usize = 500;
const MILESTONES: usize = 50;
/// The most characters of the project's brief.
const BRIEF_CHARS: usize = 20_000;
/// The most moves a card keeps: the latest.
const MOVES: usize = 50;

/// Where a card stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Column {
    /// Not begun.
    #[default]
    Todo,
    /// Being worked on.
    Doing,
    /// Finished work that waits for the person.
    Checking,
    /// Really finished.
    Done,
}

impl Column {
    /// Every column, in the order a board shows them.
    pub const ALL: [Self; 4] = [Self::Todo, Self::Doing, Self::Checking, Self::Done];
}

/// Who moved a card.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Mover {
    /// The person.
    Person,
    /// An agent.
    Agent,
}

/// One move of a card.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct CardMove {
    /// When, in seconds since 1970.
    pub at: u64,
    /// The column it left; none when the card was added.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<Column>,
    /// The column it went to.
    pub to: Column,
    /// Who moved it.
    pub by: Mover,
}

/// What a project is for (26.8): its problem, for whom, what is in and what is out, how success is told. Written by the
/// person or by an agent; one step back is kept, so that what an agent wrote can be taken back.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Brief {
    /// The text, in Markdown; empty while none is written.
    #[serde(default)]
    pub text: String,
    /// The text before the last change; none when there is nothing to go back to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous: Option<String>,
    /// Who wrote it last; none while nobody has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub written_by: Option<Mover>,
    /// When it was last written, in seconds since 1970.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub written_at: Option<u64>,
}

impl Brief {
    fn is_unwritten(&self) -> bool {
        self.text.is_empty() && self.previous.is_none() && self.written_by.is_none()
    }
}

/// A part of a project to work on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Card {
    /// A stable id.
    pub id: String,
    /// What it is, in a line.
    pub title: String,
    /// What is to do, and when it is done, in Markdown.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    /// Where it stands.
    pub column: Column,
    /// An `http` address that goes with it: an issue, a pull request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    /// The milestone it works towards, by its id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub milestone: Option<String>,
    /// The role of a team that has the card (29.4), by its id: given by the person or the lead, or taken by the role. None
    /// when nobody has it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignee: Option<String>,
    /// Who added it (26.12); none for a card written before this was kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_by: Option<Mover>,
    /// When it was added, in seconds since 1970.
    pub created_at: u64,
    /// When it last changed or moved.
    pub updated_at: u64,
    /// Its moves, the earliest first: the latest fifty of them.
    #[serde(default)]
    pub moves: Vec<CardMove>,
}

/// A large step of a project, made of cards. How far it is, is counted from its cards; that it is reached is the
/// person's to say.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Milestone {
    /// A stable id.
    pub id: String,
    /// What it is, in a line.
    pub title: String,
    /// When it is reached, in Markdown.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    /// When it was reached, in seconds since 1970; none while it is not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reached_at: Option<u64>,
    /// The day it begins, as `YYYY-MM-DD`; none when not set (26.9).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub starts_on: Option<String>,
    /// The day it is due, as `YYYY-MM-DD`; none when not set. Never before `starts_on`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due_on: Option<String>,
    /// Who added it (26.12); none for a milestone written before this was kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_by: Option<Mover>,
    /// When it was added, in seconds since 1970.
    pub created_at: u64,
    /// When it last changed.
    pub updated_at: u64,
}

/// A milestone to add.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct NewMilestone {
    /// Its title, never empty.
    pub title: String,
    /// Its text.
    #[serde(default)]
    pub text: String,
    /// The day it begins, as `YYYY-MM-DD` (empty or none: not set).
    #[serde(default)]
    pub starts_on: Option<String>,
    /// The day it is due, as `YYYY-MM-DD` (empty or none: not set).
    #[serde(default)]
    pub due_on: Option<String>,
    /// Who adds it: never read from a request, so that a caller cannot say it is someone else. None is the person.
    #[serde(skip)]
    pub by: Option<Mover>,
}

/// What changes in a milestone: each field left `None` stays as it is.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct MilestoneChange {
    /// A new title, never empty.
    pub title: Option<String>,
    /// A new text (empty clears it).
    pub text: Option<String>,
    /// Whether it is reached; reaching one already reached keeps its date.
    pub reached: Option<bool>,
    /// A new first day, as `YYYY-MM-DD` (empty clears it).
    #[serde(default)]
    pub starts_on: Option<String>,
    /// A new due day, as `YYYY-MM-DD` (empty clears it).
    #[serde(default)]
    pub due_on: Option<String>,
}

/// A card to add.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct NewCard {
    /// Its title, never empty.
    pub title: String,
    /// Its text.
    #[serde(default)]
    pub text: String,
    /// The column it starts in.
    #[serde(default)]
    pub column: Column,
    /// Its link (empty for none).
    #[serde(default)]
    pub link: String,
    /// The id of its milestone (empty for none).
    #[serde(default)]
    pub milestone: String,
    /// The id of the role that has it (empty for none).
    #[serde(default)]
    pub assignee: String,
}

/// What changes in a card: each field left `None` stays as it is.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct CardChange {
    /// A new title, never empty.
    pub title: Option<String>,
    /// A new text (empty clears it).
    pub text: Option<String>,
    /// A new link (empty takes it off).
    pub link: Option<String>,
    /// A new milestone, by its id (empty takes it off).
    pub milestone: Option<String>,
    /// A new assignee, by the role's id (empty takes it off).
    pub assignee: Option<String>,
}

/// The boards of the projects. A platform may keep them for a team; locally they are files of the app's data.
pub trait Boards: Send + Sync {
    /// The cards of `project`, column by column in the order of [`Column::ALL`], each column from its top.
    ///
    /// # Errors
    /// The record cannot be read.
    fn cards(&self, project: &str) -> seshat_core_types::Result<Vec<Card>>;

    /// Adds a card at the bottom of its column.
    ///
    /// # Errors
    /// The card is refused (an empty title, a text or a link too long, a link that is no `http` address, a full
    /// board), or the record cannot be read or written.
    fn add(&self, project: &str, card: NewCard, by: Mover) -> seshat_core_types::Result<Card>;

    /// Changes the card `id`; `None` when there is none.
    ///
    /// # Errors
    /// The change is refused, as for [`add`](Self::add) (the card is then left as it was), or the record cannot be read
    /// or written.
    fn change(&self, project: &str, id: &str, change: CardChange) -> seshat_core_types::Result<Option<Card>>;

    /// Puts the card `id` in `column` at `place`, counted from the top and the card itself not counted; at the bottom
    /// when `place` is `None` or past the end. Only a change of column is kept among its moves. `None` when there is no
    /// such card.
    ///
    /// # Errors
    /// The record cannot be read or written.
    fn move_card(
        &self,
        project: &str,
        id: &str,
        column: Column,
        place: Option<usize>,
        by: Mover,
    ) -> seshat_core_types::Result<Option<Card>>;

    /// Removes the card `id`; `false` when there was none.
    ///
    /// # Errors
    /// The record cannot be read or written.
    fn remove(&self, project: &str, id: &str) -> seshat_core_types::Result<bool>;

    /// The milestones of `project`, in the order they were added.
    ///
    /// # Errors
    /// The record cannot be read.
    fn milestones(&self, project: &str) -> seshat_core_types::Result<Vec<Milestone>>;

    /// Adds a milestone after the others.
    ///
    /// # Errors
    /// The milestone is refused (an empty title, a title or a text too long, a full board), or the record cannot be read or
    /// written.
    fn add_milestone(&self, project: &str, milestone: NewMilestone) -> seshat_core_types::Result<Milestone>;

    /// Changes the milestone `id`; `None` when there is none.
    ///
    /// # Errors
    /// The change is refused, as for [`add_milestone`](Self::add_milestone) (the milestone is then left as it was), or the record
    /// cannot be read or written.
    fn change_milestone(
        &self,
        project: &str,
        id: &str,
        change: MilestoneChange,
    ) -> seshat_core_types::Result<Option<Milestone>>;

    /// Removes the milestone `id`, its cards staying without a milestone; `false` when there was none.
    ///
    /// # Errors
    /// The record cannot be read or written.
    fn remove_milestone(&self, project: &str, id: &str) -> seshat_core_types::Result<bool>;

    /// The brief of `project`: unwritten (an empty text) until someone writes it.
    ///
    /// # Errors
    /// The record cannot be read.
    fn brief(&self, project: &str) -> seshat_core_types::Result<Brief>;

    /// Writes the brief of `project` whole, keeping the text it replaces as one step back. The same text again changes
    /// nothing, not even the step back.
    ///
    /// # Errors
    /// The text is too long, or the record cannot be read or written.
    fn set_brief(&self, project: &str, text: &str, by: Mover) -> seshat_core_types::Result<Brief>;

    /// Takes the brief back to the text before its last change (said by the person); `None` when there is no such text.
    ///
    /// # Errors
    /// The record cannot be read or written.
    fn restore_brief(&self, project: &str) -> seshat_core_types::Result<Option<Brief>>;

    /// Whether the project's turns are given the method of working with the board (26.7). On until the person turns
    /// it off.
    ///
    /// # Errors
    /// The record cannot be read.
    fn method(&self, project: &str) -> seshat_core_types::Result<bool>;

    /// Turns the method of working with the board on or off for `project`.
    ///
    /// # Errors
    /// The record cannot be read or written.
    fn set_method(&self, project: &str, on: bool) -> seshat_core_types::Result<()>;

    /// Removes the whole board of a project that is no more.
    ///
    /// # Errors
    /// The record cannot be removed.
    fn forget(&self, project: &str) -> seshat_core_types::Result<()>;
}

/// A board as its file holds it.
#[derive(Default, Serialize, Deserialize)]
struct Board {
    /// The cards; those of one column are in its order.
    cards: Vec<Card>,
    /// The milestones, in the order they were added.
    #[serde(default)]
    milestones: Vec<Milestone>,
    /// The project's brief (26.8); nothing is written for one that is unwritten.
    #[serde(default, skip_serializing_if = "Brief::is_unwritten")]
    brief: Brief,
    /// Whether the method of working with the board is given to the agent (26.7); none while the person has not chosen,
    /// which is on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    method: Option<bool>,
}

/// Boards kept in a folder, a file for each project.
#[derive(Debug)]
pub struct LocalBoards {
    folder: PathBuf,
    lock: Mutex<()>,
}

impl LocalBoards {
    /// Boards kept in `folder` (created with the first card).
    #[must_use]
    pub fn new(folder: impl Into<PathBuf>) -> Self {
        Self {
            folder: folder.into(),
            lock: Mutex::new(()),
        }
    }

    fn held(&self) -> MutexGuard<'_, ()> {
        // The lock guards the files, which a write replaces whole: nothing half done stays behind a panic.
        self.lock.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn file(&self, project: &str) -> seshat_core_types::Result<PathBuf> {
        Ok(self.folder.join(format!("{}.json", safe_component(project)?)))
    }

    fn read(&self, project: &str) -> seshat_core_types::Result<Board> {
        let file = self.file(project)?;
        match std::fs::read_to_string(&file) {
            Ok(text) => {
                serde_json::from_str(&text).map_err(|e| storage(format!("`{}` is not a board", file.display()), e))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Board::default()),
            Err(e) => Err(storage(format!("`{}` could not be read", file.display()), e)),
        }
    }

    fn write(&self, project: &str, board: &Board) -> seshat_core_types::Result<()> {
        let text = serde_json::to_vec_pretty(board).map_err(|e| storage("the board could not be encoded", e))?;
        write_atomic(&self.file(project)?, &text)
    }
}

/// `title` as kept: trimmed, one line, neither empty nor too long.
fn title(title: &str) -> seshat_core_types::Result<String> {
    let title = title.trim();
    if title.is_empty() {
        return Err(invalid("a card's title cannot be empty"));
    }
    if title.chars().count() > TITLE_CHARS {
        return Err(invalid(format!("a card's title has at most {TITLE_CHARS} characters")));
    }
    if title.chars().any(char::is_control) {
        return Err(invalid("a card's title is one line"));
    }
    Ok(title.to_owned())
}

/// Refuses a new card that [`LocalBoards`] would refuse for what it holds, before anyone is asked about it; its
/// title as it would be kept. Whether its milestone exists is for the board to say.
pub(crate) fn checked(card: &NewCard) -> seshat_core_types::Result<String> {
    text(&card.text)?;
    link(&card.link)?;
    title(&card.title)
}

/// `assignee` as kept on a card: none when empty, else a plain id (whether the team has such a role is for the caller).
fn assignee(id: &str) -> seshat_core_types::Result<Option<String>> {
    let id = id.trim();
    if id.is_empty() {
        return Ok(None);
    }
    if id.len() > 64
        || !id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
    {
        return Err(invalid(format!("`{id}` is not a role id")));
    }
    Ok(Some(id.to_owned()))
}

/// `milestone` as kept on a card: none when empty, else the id of a milestone of `milestones`.
fn milestone_of(milestones: &[Milestone], milestone: &str) -> seshat_core_types::Result<Option<String>> {
    let milestone = milestone.trim();
    if milestone.is_empty() {
        return Ok(None);
    }
    if milestones.iter().any(|known| known.id == milestone) {
        return Ok(Some(milestone.to_owned()));
    }
    Err(invalid(format!("there is no milestone `{milestone}` on this board")))
}

/// `day` as kept on a milestone: none when empty, else a real calendar day written `YYYY-MM-DD`.
fn day(day: &str) -> seshat_core_types::Result<Option<String>> {
    let day = day.trim();
    if day.is_empty() {
        return Ok(None);
    }
    let bad = || invalid(format!("`{day}` is not a day: write it as YYYY-MM-DD"));
    let bytes = day.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return Err(bad());
    }
    let number = |from: usize, to: usize| -> Option<u32> {
        let part = day.get(from..to)?;
        if part.bytes().all(|b| b.is_ascii_digit()) {
            part.parse().ok()
        } else {
            None
        }
    };
    let (Some(year), Some(month), Some(of_month)) = (number(0, 4), number(5, 7), number(8, 10)) else {
        return Err(bad());
    };
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let longest = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return Err(bad()),
    };
    if year == 0 || of_month == 0 || of_month > longest {
        return Err(bad());
    }
    Ok(Some(day.to_owned()))
}

/// Refuses a due day before the first day (days written alike compare as text).
fn ordered(starts_on: Option<&str>, due_on: Option<&str>) -> seshat_core_types::Result<()> {
    match (starts_on, due_on) {
        (Some(start), Some(due)) if due < start => Err(invalid(format!(
            "a milestone cannot be due ({due}) before it starts ({start})"
        ))),
        _ => Ok(()),
    }
}

fn text(text: &str) -> seshat_core_types::Result<String> {
    if text.chars().count() > TEXT_CHARS {
        return Err(invalid(format!("a card's text has at most {TEXT_CHARS} characters")));
    }
    Ok(text.trim_end().to_owned())
}

/// `link` as kept: none when empty, else an address a page may open.
fn link(link: &str) -> seshat_core_types::Result<Option<String>> {
    let link = link.trim();
    if link.is_empty() {
        return Ok(None);
    }
    if link.chars().count() > LINK_CHARS {
        return Err(invalid(format!("a card's link has at most {LINK_CHARS} characters")));
    }
    // Only these: a page opens it, and a `javascript:` or `file:` address would do more than show a page.
    let lower = link.to_ascii_lowercase();
    let address = ["https://", "http://"]
        .iter()
        .any(|scheme| lower.strip_prefix(scheme).is_some_and(|rest| !rest.is_empty()));
    if !address || link.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(invalid("a card's link is an http or https address"));
    }
    Ok(Some(link.to_owned()))
}

/// Where in `cards` a card goes to be at `place` among those of `column`.
fn index_in(cards: &[Card], column: Column, place: Option<usize>) -> usize {
    let mut of_column = cards.iter().enumerate().filter(|(_, card)| card.column == column);
    match place.and_then(|place| of_column.nth(place)) {
        Some((index, _)) => index,
        // Past the last of them: the end of the list is the bottom of every column.
        None => cards.len(),
    }
}

impl Boards for LocalBoards {
    fn cards(&self, project: &str) -> seshat_core_types::Result<Vec<Card>> {
        let _held = self.held();
        let mut cards = self.read(project)?.cards;
        // A stable sort: each column keeps its own order.
        cards.sort_by_key(|card| Column::ALL.iter().position(|column| *column == card.column));
        Ok(cards)
    }

    fn add(&self, project: &str, card: NewCard, by: Mover) -> seshat_core_types::Result<Card> {
        let at = now();
        let given_milestone = card.milestone.clone();
        let mut card = Card {
            id: new_id("card"),
            title: title(&card.title)?,
            text: text(&card.text)?,
            column: card.column,
            link: link(&card.link)?,
            milestone: None,
            assignee: assignee(&card.assignee)?,
            created_by: Some(by),
            created_at: at,
            updated_at: at,
            moves: vec![CardMove {
                at,
                from: None,
                to: card.column,
                by,
            }],
        };
        let _held = self.held();
        let mut board = self.read(project)?;
        if board.cards.len() >= CARDS {
            return Err(invalid(format!("a board has at most {CARDS} cards: remove some first")));
        }
        card.milestone = milestone_of(&board.milestones, &given_milestone)?;
        board.cards.push(card.clone());
        self.write(project, &board)?;
        Ok(card)
    }

    fn change(&self, project: &str, id: &str, change: CardChange) -> seshat_core_types::Result<Option<Card>> {
        // All of it is checked before any of it is applied.
        let new_title = change.title.as_deref().map(title).transpose()?;
        let new_text = change.text.as_deref().map(text).transpose()?;
        let new_link = change.link.as_deref().map(link).transpose()?;
        let new_assignee = change.assignee.as_deref().map(assignee).transpose()?;
        let _held = self.held();
        let mut board = self.read(project)?;
        let new_milestone = change
            .milestone
            .as_deref()
            .map(|milestone| milestone_of(&board.milestones, milestone))
            .transpose()?;
        let Some(card) = board.cards.iter_mut().find(|card| card.id == id) else {
            return Ok(None);
        };
        if let Some(title) = new_title {
            card.title = title;
        }
        if let Some(text) = new_text {
            card.text = text;
        }
        if let Some(link) = new_link {
            card.link = link;
        }
        if let Some(milestone) = new_milestone {
            card.milestone = milestone;
        }
        if let Some(assignee) = new_assignee {
            card.assignee = assignee;
        }
        card.updated_at = now();
        let changed = card.clone();
        self.write(project, &board)?;
        Ok(Some(changed))
    }

    fn move_card(
        &self,
        project: &str,
        id: &str,
        column: Column,
        place: Option<usize>,
        by: Mover,
    ) -> seshat_core_types::Result<Option<Card>> {
        let _held = self.held();
        let mut board = self.read(project)?;
        let Some(index) = board.cards.iter().position(|card| card.id == id) else {
            return Ok(None);
        };
        let mut card = board.cards.remove(index);
        let at = now();
        if card.column != column {
            card.moves.push(CardMove {
                at,
                from: Some(card.column),
                to: column,
                by,
            });
            let over = card.moves.len().saturating_sub(MOVES);
            card.moves.drain(..over);
            card.column = column;
        }
        card.updated_at = at;
        let index = index_in(&board.cards, column, place);
        board.cards.insert(index, card.clone());
        self.write(project, &board)?;
        Ok(Some(card))
    }

    fn remove(&self, project: &str, id: &str) -> seshat_core_types::Result<bool> {
        let _held = self.held();
        let mut board = self.read(project)?;
        let before = board.cards.len();
        board.cards.retain(|card| card.id != id);
        if board.cards.len() == before {
            return Ok(false);
        }
        self.write(project, &board)?;
        Ok(true)
    }

    fn milestones(&self, project: &str) -> seshat_core_types::Result<Vec<Milestone>> {
        let _held = self.held();
        Ok(self.read(project)?.milestones)
    }

    fn add_milestone(&self, project: &str, milestone: NewMilestone) -> seshat_core_types::Result<Milestone> {
        let at = now();
        let starts_on = milestone.starts_on.as_deref().map(day).transpose()?.flatten();
        let due_on = milestone.due_on.as_deref().map(day).transpose()?.flatten();
        ordered(starts_on.as_deref(), due_on.as_deref())?;
        let milestone = Milestone {
            id: new_id("milestone"),
            title: title(&milestone.title)?,
            text: text(&milestone.text)?,
            reached_at: None,
            starts_on,
            due_on,
            created_by: Some(milestone.by.unwrap_or(Mover::Person)),
            created_at: at,
            updated_at: at,
        };
        let _held = self.held();
        let mut board = self.read(project)?;
        if board.milestones.len() >= MILESTONES {
            return Err(invalid(format!(
                "a board has at most {MILESTONES} milestones: remove some first"
            )));
        }
        board.milestones.push(milestone.clone());
        self.write(project, &board)?;
        Ok(milestone)
    }

    fn change_milestone(
        &self,
        project: &str,
        id: &str,
        change: MilestoneChange,
    ) -> seshat_core_types::Result<Option<Milestone>> {
        let new_title = change.title.as_deref().map(title).transpose()?;
        let new_text = change.text.as_deref().map(text).transpose()?;
        let new_start = change.starts_on.as_deref().map(day).transpose()?;
        let new_due = change.due_on.as_deref().map(day).transpose()?;
        let _held = self.held();
        let mut board = self.read(project)?;
        let Some(milestone) = board.milestones.iter_mut().find(|milestone| milestone.id == id) else {
            return Ok(None);
        };
        let starts_on = new_start.unwrap_or_else(|| milestone.starts_on.clone());
        let due_on = new_due.unwrap_or_else(|| milestone.due_on.clone());
        ordered(starts_on.as_deref(), due_on.as_deref())?;
        if let Some(title) = new_title {
            milestone.title = title;
        }
        if let Some(text) = new_text {
            milestone.text = text;
        }
        milestone.starts_on = starts_on;
        milestone.due_on = due_on;
        let at = now();
        match change.reached {
            Some(true) if milestone.reached_at.is_none() => milestone.reached_at = Some(at),
            Some(false) => milestone.reached_at = None,
            _ => {}
        }
        milestone.updated_at = at;
        let changed = milestone.clone();
        self.write(project, &board)?;
        Ok(Some(changed))
    }

    fn remove_milestone(&self, project: &str, id: &str) -> seshat_core_types::Result<bool> {
        let _held = self.held();
        let mut board = self.read(project)?;
        let before = board.milestones.len();
        board.milestones.retain(|milestone| milestone.id != id);
        if board.milestones.len() == before {
            return Ok(false);
        }
        for card in board
            .cards
            .iter_mut()
            .filter(|card| card.milestone.as_deref() == Some(id))
        {
            card.milestone = None;
        }
        self.write(project, &board)?;
        Ok(true)
    }

    fn brief(&self, project: &str) -> seshat_core_types::Result<Brief> {
        let _held = self.held();
        Ok(self.read(project)?.brief)
    }

    fn set_brief(&self, project: &str, text: &str, by: Mover) -> seshat_core_types::Result<Brief> {
        let text = text.trim_end();
        if text.chars().count() > BRIEF_CHARS {
            return Err(invalid(format!("the brief has at most {BRIEF_CHARS} characters")));
        }
        let _held = self.held();
        let mut board = self.read(project)?;
        if board.brief.text == text {
            return Ok(board.brief);
        }
        board.brief = Brief {
            previous: Some(std::mem::take(&mut board.brief.text)),
            text: text.to_owned(),
            written_by: Some(by),
            written_at: Some(now()),
        };
        self.write(project, &board)?;
        Ok(board.brief)
    }

    fn restore_brief(&self, project: &str) -> seshat_core_types::Result<Option<Brief>> {
        let _held = self.held();
        let mut board = self.read(project)?;
        let Some(previous) = board.brief.previous.take() else {
            return Ok(None);
        };
        board.brief = Brief {
            text: previous,
            previous: None,
            written_by: Some(Mover::Person),
            written_at: Some(now()),
        };
        self.write(project, &board)?;
        Ok(Some(board.brief))
    }

    fn method(&self, project: &str) -> seshat_core_types::Result<bool> {
        let _held = self.held();
        Ok(self.read(project)?.method.unwrap_or(true))
    }

    fn set_method(&self, project: &str, on: bool) -> seshat_core_types::Result<()> {
        let _held = self.held();
        let mut board = self.read(project)?;
        if board.method.unwrap_or(true) == on {
            return Ok(());
        }
        board.method = Some(on);
        self.write(project, &board)
    }

    fn forget(&self, project: &str) -> seshat_core_types::Result<()> {
        let file = self.file(project)?;
        let _held = self.held();
        match std::fs::remove_file(&file) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(storage(format!("`{}` could not be removed", file.display()), e)),
        }
    }
}
