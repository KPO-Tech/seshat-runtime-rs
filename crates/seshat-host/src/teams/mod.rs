//! Teams (29.1): a named group of agents, whose roles ([`crate::Roles`]) are its members, optionally linked to one project. A
//! team lives beside the projects, not inside one: it has its own page, it may work in no project at all (each member may
//! have its own environment, 29.7), and its mailbox, meetings and playbooks come later.
//!
//! Teams are a platform seam, as boards are: [`Teams`] is what a shared record will give, [`LocalTeams`] keeps them in one
//! file of the app's data. Every change is applied under a lock.

pub(crate) mod artifact_tools;
pub(crate) mod mailbox;
pub(crate) mod mailbox_tools;
pub(crate) mod meeting_desk;
pub(crate) mod meeting_tools;
pub(crate) mod playbooks;
pub(crate) mod role_sessions;
pub(crate) mod roles;
pub(crate) mod schedule_tools;
pub(crate) mod scheduled;
pub(crate) mod team_asks;
pub(crate) mod team_board_tools;
pub(crate) mod team_memory_tools;
pub(crate) mod team_prompt;
pub(crate) mod wake;
pub(crate) mod workspaces;

use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};

use crate::util::{invalid, storage, write_atomic};

/// The tools of a team that a read-only role keeps (29.4): they talk to the team, take or flag the role's own card, keep
/// its notes and speak in a meeting, and change no file. Handing out work (`board_assign`), calling or closing a meeting
/// and the project's board tools stay refused.
pub(crate) const READ_ONLY_TEAM_TOOLS: [&str; 7] = [
    "mailbox_send",
    "mailbox_read",
    "board_claim",
    "board_blocked",
    "team_memory_save",
    "team_memory_forget",
    "meeting_say",
];

/// The most characters of a team's name.
const NAME_CHARS: usize = 80;
/// The most characters of a team's description.
const DESCRIPTION_CHARS: usize = 2_000;
/// The most teams a person keeps.
const TEAMS: usize = 100;

/// A team. Never holds a secret.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Team {
    /// Its id: lower case letters, digits, `-` and `_`.
    pub id: String,
    /// What the person calls it (`Release team`). Unique among teams.
    pub name: String,
    /// What it is for, in a few lines.
    #[serde(default)]
    pub description: String,
    /// The project it works in, if it is linked to one: its folder is where the members run. A team with none works in
    /// the project of the conversation that starts it, or in places of its own (29.7).
    #[serde(default)]
    pub project: Option<String>,
}

impl Team {
    /// A team with an id and a name, linked to no project (set the description and the project after).
    #[must_use]
    pub fn new(id: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            description: String::new(),
            project: None,
        }
    }

    /// The same team, linked to `project`.
    #[must_use]
    pub fn in_project(mut self, project: impl Into<String>) -> Self {
        self.project = Some(project.into());
        self
    }
}

/// The teams. A platform may keep them for an organisation; locally they are one file of the app's data.
pub trait Teams: Send + Sync {
    /// The teams, in the order they were made; only those of `project` when it is given.
    ///
    /// # Errors
    /// The record cannot be read.
    fn list(&self, project: Option<&str>) -> seshat_core_types::Result<Vec<Team>>;

    /// The team `id`.
    ///
    /// # Errors
    /// The record cannot be read.
    fn get(&self, id: &str) -> seshat_core_types::Result<Option<Team>>;

    /// Adds a team, or replaces the one with the same id (its place in the list is kept).
    ///
    /// # Errors
    /// The id is not lower case letters, digits, `-` and `_`; the name is empty, too long, on several lines or taken by
    /// another team; the description is too long; there are too many teams; or the record cannot be
    /// read or written. Whether the project exists is the caller's to check.
    fn upsert(&self, team: Team) -> seshat_core_types::Result<Team>;

    /// Removes the team `id`; `false` when there was none.
    ///
    /// # Errors
    /// The record cannot be read or written.
    fn remove(&self, id: &str) -> seshat_core_types::Result<bool>;

    /// Removes every team of `project` (it was removed) and gives their ids, so that their roles can go too.
    ///
    /// # Errors
    /// The record cannot be read or written.
    fn forget_project(&self, project: &str) -> seshat_core_types::Result<Vec<String>>;
}

/// Teams kept in one file.
#[derive(Debug)]
pub struct LocalTeams {
    file: PathBuf,
    lock: Mutex<()>,
}

impl LocalTeams {
    /// Teams kept in `file` (created with the first team).
    #[must_use]
    pub fn new(file: impl Into<PathBuf>) -> Self {
        Self {
            file: file.into(),
            lock: Mutex::new(()),
        }
    }

    fn held(&self) -> MutexGuard<'_, ()> {
        // The lock guards a file that a write replaces whole: nothing half done stays behind a panic.
        self.lock.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn read(&self) -> seshat_core_types::Result<Vec<Team>> {
        match std::fs::read_to_string(&self.file) {
            Ok(text) => serde_json::from_str(&text)
                .map_err(|e| storage(format!("`{}` is not a list of teams", self.file.display()), e)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(storage(format!("`{}` could not be read", self.file.display()), e)),
        }
    }

    fn write(&self, teams: &[Team]) -> seshat_core_types::Result<()> {
        let text = serde_json::to_vec_pretty(teams).map_err(|e| storage("the teams could not be encoded", e))?;
        write_atomic(&self.file, &text)
    }
}

/// `team` as it is kept, or why it is refused.
fn checked(team: Team) -> seshat_core_types::Result<Team> {
    let ok = !team.id.is_empty()
        && team.id.len() <= 64
        && team
            .id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
    if !ok {
        return Err(invalid(format!(
            "`{}` is not a valid team id (lower case letters, digits, `-` and `_`)",
            team.id
        )));
    }
    let name = team.name.trim();
    if name.is_empty() {
        return Err(invalid("a team needs a name"));
    }
    if name.chars().count() > NAME_CHARS {
        return Err(invalid(format!("a team's name has at most {NAME_CHARS} characters")));
    }
    if name.chars().any(char::is_control) {
        return Err(invalid("a team's name is one line"));
    }
    if team.description.chars().count() > DESCRIPTION_CHARS {
        return Err(invalid(format!(
            "a team's description has at most {DESCRIPTION_CHARS} characters"
        )));
    }
    Ok(Team {
        name: name.to_owned(),
        description: team.description.trim().to_owned(),
        project: team.project.map(|p| p.trim().to_owned()).filter(|p| !p.is_empty()),
        ..team
    })
}

impl Teams for LocalTeams {
    fn list(&self, project: Option<&str>) -> seshat_core_types::Result<Vec<Team>> {
        let _held = self.held();
        let mut all = self.read()?;
        if let Some(project) = project {
            all.retain(|team| team.project.as_deref() == Some(project));
        }
        Ok(all)
    }

    fn get(&self, id: &str) -> seshat_core_types::Result<Option<Team>> {
        let _held = self.held();
        Ok(self.read()?.into_iter().find(|team| team.id == id))
    }

    fn upsert(&self, team: Team) -> seshat_core_types::Result<Team> {
        let team = checked(team)?;
        let _held = self.held();
        let mut all = self.read()?;
        // A name recognises one team: two cannot share it.
        if all
            .iter()
            .any(|other| other.id != team.id && other.name.to_lowercase() == team.name.to_lowercase())
        {
            return Err(invalid(format!("another team is already called `{}`", team.name)));
        }
        if let Some(slot) = all.iter_mut().find(|other| other.id == team.id) {
            slot.clone_from(&team);
        } else {
            if all.len() >= TEAMS {
                return Err(invalid(format!("there are at most {TEAMS} teams")));
            }
            all.push(team.clone());
        }
        self.write(&all)?;
        Ok(team)
    }

    fn remove(&self, id: &str) -> seshat_core_types::Result<bool> {
        let _held = self.held();
        let mut all = self.read()?;
        let before = all.len();
        all.retain(|team| team.id != id);
        if all.len() == before {
            return Ok(false);
        }
        self.write(&all)?;
        Ok(true)
    }

    fn forget_project(&self, project: &str) -> seshat_core_types::Result<Vec<String>> {
        let _held = self.held();
        let mut all = self.read()?;
        let gone: Vec<String> = all
            .iter()
            .filter(|team| team.project.as_deref() == Some(project))
            .map(|team| team.id.clone())
            .collect();
        if gone.is_empty() {
            return Ok(gone);
        }
        all.retain(|team| team.project.as_deref() != Some(project));
        self.write(&all)?;
        Ok(gone)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn teams() -> (tempfile::TempDir, LocalTeams) {
        let dir = tempfile::tempdir().unwrap();
        let store = LocalTeams::new(dir.path().join("teams.json"));
        (dir, store)
    }

    #[test]
    fn a_team_is_kept_with_its_project_and_survives_a_new_store() {
        let (dir, store) = teams();
        let mut team = Team::new("release", " Release team ").in_project("p1");
        team.description = " Ships the releases. ".into();
        let kept = store.upsert(team).unwrap();
        assert_eq!(
            (kept.name.as_str(), kept.description.as_str()),
            ("Release team", "Ships the releases.")
        );
        store.upsert(Team::new("docs", "Docs").in_project("p2")).unwrap();
        store.upsert(Team::new("free", "Free")).unwrap();
        assert_eq!(store.list(None).unwrap().len(), 3, "a team needs no project");
        assert_eq!(store.list(Some("p1")).unwrap(), std::slice::from_ref(&kept));
        let again = LocalTeams::new(dir.path().join("teams.json"));
        assert_eq!(again.get("release").unwrap(), Some(kept));
        assert!(again.remove("release").unwrap());
        assert!(!again.remove("release").unwrap());
    }

    #[test]
    fn what_cannot_be_a_team_is_refused() {
        let (_dir, store) = teams();
        for bad in [
            Team::new("Bad Id", "x"),
            Team::new("", "x"),
            Team::new("ok", "  "),
            Team::new("ok", "a\nb"),
        ] {
            assert!(store.upsert(bad).is_err());
        }
        let mut long = Team::new("ok", "Ok");
        long.description = "x".repeat(DESCRIPTION_CHARS + 1);
        assert!(store.upsert(long).is_err());
    }

    #[test]
    fn two_teams_cannot_share_a_name() {
        let (_dir, store) = teams();
        store.upsert(Team::new("a", "Alpha")).unwrap();
        assert!(store.upsert(Team::new("b", "alpha")).is_err());
        let renamed = store.upsert(Team::new("a", "Alpha two")).unwrap();
        assert_eq!(
            renamed.name, "Alpha two",
            "a team may be saved again under its own name"
        );
    }

    #[test]
    fn the_teams_of_a_removed_project_go_and_their_ids_come_back() {
        let (_dir, store) = teams();
        store.upsert(Team::new("a", "A").in_project("p")).unwrap();
        store.upsert(Team::new("b", "B").in_project("p")).unwrap();
        store.upsert(Team::new("c", "C").in_project("q")).unwrap();
        store.upsert(Team::new("d", "D")).unwrap();
        assert_eq!(store.forget_project("p").unwrap(), ["a", "b"]);
        assert_eq!(store.list(None).unwrap().len(), 2, "a team of no project stays");
        assert!(store.forget_project("p").unwrap().is_empty());
    }
}
