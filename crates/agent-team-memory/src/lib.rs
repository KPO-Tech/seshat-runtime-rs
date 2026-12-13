//! The memory of a team (phase 29, step 29.3b).
//!
//! Each role keeps a **private** memory; the team has a small **shared** one that roles publish to on purpose. Two rules hold
//! here and not in the callers:
//!
//! - **A private entry is read by its role only.** Every read names the role it is for, and returns that role's own entries
//!   and the team's, never another role's. There is no call that gives one role another's private entries; the person's audit
//!   ([`TeamMemory::audit`]) is the only way to see them all.
//! - **Everything has an author, a time and an access.** An entry says who wrote it (a role, or the person), when, and whether
//!   it is private or the team's. A shared entry is shown to a reader as data written by that role, never as an instruction.
//!
//! The memory is small on purpose: an entry holds a few hundred characters, a role keeps a limited number, and the team's
//! shared memory is a limited size, so what is shared is what matters. Past a limit an entry is refused, not trimmed. A
//! forgotten entry is retired, not erased: the file of a team is append-only and is its own audit.

use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Serialize};

/// The author that is the person, not a role.
pub const PERSON: &str = "person";

/// Who may read an entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    /// Its author only.
    Private,
    /// Every role of the team.
    Team,
}

/// An entry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// Its id, given by the memory.
    pub id: String,
    /// The team.
    pub team: String,
    /// Who wrote it: a role, or [`PERSON`].
    pub author: String,
    /// Who may read it.
    pub access: Access,
    /// A short plain name: writing again under the same key replaces the entry (the old one is retired).
    pub key: Option<String>,
    /// What is remembered.
    pub text: String,
    /// When, in seconds since the Unix epoch.
    pub at: u64,
}

impl Entry {
    /// How a role that reads the entry is shown it: who wrote it and when, and that it is data.
    #[must_use]
    pub fn framing(&self) -> String {
        let who = if self.author == PERSON {
            "the person".to_owned()
        } else {
            format!("the role `{}`", self.author)
        };
        let scope = match self.access {
            Access::Private => "your own memory",
            Access::Team => "the team's shared memory",
        };
        format!(
            "- `{}` ({scope}, written by {who} at {}): {}",
            self.id, self.at, self.text
        )
    }
}

/// What is written: who may read it, an optional key, and the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Write<'a> {
    /// Who may read it.
    pub access: Access,
    /// A short plain name that makes writing it again a replacement.
    pub key: Option<&'a str>,
    /// What to remember.
    pub text: &'a str,
}

/// The limits of a memory. An entry past one is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// The longest entry, in characters.
    pub max_text: usize,
    /// The entries one role keeps private.
    pub max_private: usize,
    /// The entries the team shares.
    pub max_shared: usize,
    /// The characters the team's shared entries hold in all.
    pub max_shared_chars: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_text: 600,
            max_private: 100,
            max_shared: 50,
            max_shared_chars: 12_000,
        }
    }
}

/// Why the memory refused.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[non_exhaustive]
pub enum MemoryError {
    /// A name that is not a short plain one.
    #[error("`{0}` is not a plain name")]
    Name(String),
    /// The author is not of the team.
    #[error("`{0}` is not a member of this team")]
    UnknownRole(String),
    /// Nothing to remember.
    #[error("an entry cannot be empty")]
    Empty,
    /// An entry past the cap.
    #[error("an entry holds at most {max} characters, this one has {len}")]
    TooLong {
        /// The cap.
        max: usize,
        /// What was written.
        len: usize,
    },
    /// A role keeps too many.
    #[error("`{0}` already keeps as many private entries as it may; forget some first")]
    PrivateFull(String),
    /// The team shares too many, or too much.
    #[error("the team's shared memory is full ({max}); forget an entry before adding another")]
    SharedFull {
        /// The cap that was reached.
        max: String,
    },
    /// There is no such entry for the one who asks.
    #[error("there is no entry `{0}` you may forget")]
    NoSuchEntry(String),
    /// The file failed.
    #[error("the memory file failed: {0}")]
    Io(String),
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Line {
    Entry(Entry),
    Retire { id: String, by: String, at: u64 },
}

#[derive(Debug, Default)]
struct Team {
    /// Every entry ever written, in order.
    all: Vec<Entry>,
    /// The ids retired.
    retired: Vec<String>,
    next: u64,
}

impl Team {
    fn live(&self) -> impl Iterator<Item = &Entry> {
        self.all.iter().filter(|entry| !self.retired.contains(&entry.id))
    }
}

/// The memories of a host's teams, one append-only file each.
#[derive(Debug)]
pub struct TeamMemory {
    dir: PathBuf,
    limits: Limits,
    teams: Mutex<HashMap<String, Team>>,
}

fn plain(name: &str) -> Result<(), MemoryError> {
    let ok =
        !name.is_empty() && name.len() <= 64 && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if ok {
        Ok(())
    } else {
        Err(MemoryError::Name(name.to_owned()))
    }
}

fn io(error: &std::io::Error) -> MemoryError {
    MemoryError::Io(error.to_string())
}

impl TeamMemory {
    /// A memory keeping its files under `dir`.
    #[must_use]
    pub fn new(dir: impl Into<PathBuf>, limits: Limits) -> Self {
        Self {
            dir: dir.into(),
            limits,
            teams: Mutex::new(HashMap::new()),
        }
    }

    fn file(&self, team: &str) -> PathBuf {
        self.dir.join(format!("{team}.jsonl"))
    }

    fn with_team<T>(&self, team: &str, work: impl FnOnce(&mut Team) -> T) -> Result<T, MemoryError> {
        plain(team)?;
        let mut teams = self.teams.lock().unwrap_or_else(PoisonError::into_inner);
        if !teams.contains_key(team) {
            teams.insert(team.to_owned(), self.load(team)?);
        }
        let state = teams
            .get_mut(team)
            .ok_or_else(|| MemoryError::Io("no state".to_owned()))?;
        Ok(work(state))
    }

    fn load(&self, team: &str) -> Result<Team, MemoryError> {
        let mut state = Team::default();
        let text = match fs::read_to_string(self.file(team)) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(state),
            Err(error) => return Err(io(&error)),
        };
        for line in text.lines().filter(|line| !line.trim().is_empty()) {
            match serde_json::from_str::<Line>(line) {
                Ok(Line::Entry(entry)) => {
                    if let Some(number) = entry.id.strip_prefix('e').and_then(|n| n.parse::<u64>().ok()) {
                        state.next = state.next.max(number);
                    }
                    state.all.push(entry);
                }
                Ok(Line::Retire { id, .. }) => state.retired.push(id),
                Err(_) => {}
            }
        }
        Ok(state)
    }

    fn append(&self, team: &str, lines: &[Line]) -> Result<(), MemoryError> {
        fs::create_dir_all(&self.dir).map_err(|error| io(&error))?;
        let mut text = String::new();
        for line in lines {
            text.push_str(&serde_json::to_string(line).map_err(|error| MemoryError::Io(error.to_string()))?);
            text.push('\n');
        }
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.file(team))
            .and_then(|mut file| file.write_all(text.as_bytes()))
            .map_err(|error| io(&error))
    }

    /// Writes an entry by `author` (a role of the team whose roles are `roster`, or [`PERSON`]) at time `now`. An entry with
    /// the same key by the same author and access replaces the old one.
    ///
    /// # Errors
    /// The author is not of the team, the text is empty or too long, a name is not plain, a limit is reached, or the file
    /// fails.
    pub fn save(
        &self,
        team: &str,
        roster: &[String],
        author: &str,
        write: &Write<'_>,
        now: u64,
    ) -> Result<Entry, MemoryError> {
        let Write { access, key, text } = *write;
        let limits = self.limits;
        if author != PERSON && !roster.iter().any(|role| role == author) {
            return Err(MemoryError::UnknownRole(author.to_owned()));
        }
        if let Some(key) = key {
            plain(key)?;
        }
        if text.trim().is_empty() {
            return Err(MemoryError::Empty);
        }
        let len = text.chars().count();
        if len > limits.max_text {
            return Err(MemoryError::TooLong {
                max: limits.max_text,
                len,
            });
        }
        let (entry, lines) = self.with_team(team, |state| -> Result<(Entry, Vec<Line>), MemoryError> {
            let replaced: Vec<String> = state
                .live()
                .filter(|e| key.is_some() && e.key.as_deref() == key && e.author == author && e.access == access)
                .map(|e| e.id.clone())
                .collect();
            match access {
                Access::Private => {
                    let kept = state
                        .live()
                        .filter(|e| e.access == Access::Private && e.author == author && !replaced.contains(&e.id))
                        .count();
                    if kept >= limits.max_private {
                        return Err(MemoryError::PrivateFull(author.to_owned()));
                    }
                }
                Access::Team => {
                    let shared: Vec<&Entry> = state
                        .live()
                        .filter(|e| e.access == Access::Team && !replaced.contains(&e.id))
                        .collect();
                    if shared.len() >= limits.max_shared {
                        return Err(MemoryError::SharedFull {
                            max: format!("{} entries", limits.max_shared),
                        });
                    }
                    let chars: usize = shared.iter().map(|e| e.text.chars().count()).sum();
                    if chars + len > limits.max_shared_chars {
                        return Err(MemoryError::SharedFull {
                            max: format!("{} characters", limits.max_shared_chars),
                        });
                    }
                }
            }
            state.next += 1;
            let entry = Entry {
                id: format!("e{}", state.next),
                team: team.to_owned(),
                author: author.to_owned(),
                access,
                key: key.map(str::to_owned),
                text: text.trim().to_owned(),
                at: now,
            };
            let mut lines: Vec<Line> = replaced
                .iter()
                .map(|id| Line::Retire {
                    id: id.clone(),
                    by: author.to_owned(),
                    at: now,
                })
                .collect();
            lines.push(Line::Entry(entry.clone()));
            state.retired.extend(replaced);
            state.all.push(entry.clone());
            Ok((entry, lines))
        })??;
        self.append(team, &lines)?;
        Ok(entry)
    }

    /// What `role` may read: its own private entries and the team's shared ones, the oldest first. Another role's private
    /// entries are never among them.
    ///
    /// # Errors
    /// A name is not plain, or the file cannot be read.
    pub fn readable(&self, team: &str, role: &str) -> Result<Vec<Entry>, MemoryError> {
        plain(role)?;
        self.with_team(team, |state| {
            state
                .live()
                .filter(|e| e.access == Access::Team || e.author == role)
                .cloned()
                .collect()
        })
    }

    /// What `role` may read that contains `needle` (case does not matter).
    ///
    /// # Errors
    /// A name is not plain, or the file cannot be read.
    pub fn search(&self, team: &str, role: &str, needle: &str) -> Result<Vec<Entry>, MemoryError> {
        let needle = needle.to_lowercase();
        Ok(self
            .readable(team, role)?
            .into_iter()
            .filter(|e| {
                e.text.to_lowercase().contains(&needle)
                    || e.key.as_ref().is_some_and(|k| k.to_lowercase().contains(&needle))
            })
            .collect())
    }

    /// Retires an entry `role` may forget: its own, private or shared. The person may forget any (see
    /// [`forget_any`](Self::forget_any)).
    ///
    /// # Errors
    /// The entry does not exist or is another role's, or the file fails.
    pub fn forget(&self, team: &str, role: &str, id: &str, now: u64) -> Result<(), MemoryError> {
        plain(role)?;
        self.retire(team, role, id, now, false)
    }

    /// Retires any entry of the team: the person's own right.
    ///
    /// # Errors
    /// The entry does not exist, or the file fails.
    pub fn forget_any(&self, team: &str, id: &str, now: u64) -> Result<(), MemoryError> {
        self.retire(team, PERSON, id, now, true)
    }

    fn retire(&self, team: &str, by: &str, id: &str, now: u64, any: bool) -> Result<(), MemoryError> {
        let found = self.with_team(team, |state| {
            let allowed = state.live().any(|e| e.id == id && (any || e.author == by));
            if allowed {
                state.retired.push(id.to_owned());
            }
            allowed
        })?;
        if !found {
            return Err(MemoryError::NoSuchEntry(id.to_owned()));
        }
        self.append(
            team,
            &[Line::Retire {
                id: id.to_owned(),
                by: by.to_owned(),
                at: now,
            }],
        )
    }

    /// Every live entry of the team, private ones too, with who wrote each: what the person reads.
    ///
    /// # Errors
    /// The team's name is not plain, or the file cannot be read.
    pub fn audit(&self, team: &str) -> Result<Vec<Entry>, MemoryError> {
        self.with_team(team, |state| state.live().cloned().collect())
    }
}
