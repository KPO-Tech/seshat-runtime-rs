//! The roles of a team (29.1): a named agent with an identity, the tools and the skills it may use and no others, a
//! permission mode and a place to run. A role is data, kept with its team; a turn started as a role runs with exactly
//! what its record says. Ready-made templates (a CEO, a CTO, a researcher...) are there to copy and edit, and a role can be
//! written from nothing.
//!
//! Roles are a platform seam, as boards are: [`Roles`] is what a shared record will give, [`LocalRoles`] keeps one file for
//! each team in the app's data. Every change is applied under a lock.

use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};

use crate::turn::agents::AgentPreset;
use crate::util::{invalid, safe_component, storage, write_atomic};

/// The most characters of a role's name and of its title.
const NAME_CHARS: usize = 80;
/// The most characters of a role's identity.
const IDENTITY_CHARS: usize = 64_000;
/// The most roles of a team.
const ROLES: usize = 50;
/// The most skills a role may name.
const SKILLS: usize = 200;

/// How much a role may do without asking.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum RoleMode {
    /// Works to the end alone; still asks, each time, about what cannot be taken back (27.1). The default: a team is
    /// given a mission so that nobody has to approve each decision.
    #[default]
    Autonomous,
    /// Asks about what its rules cannot place.
    Smart,
    /// Reads, searches and answers; changes nothing.
    ReadOnly,
    /// Asks about nothing but removing a home, a drive or a system folder. Only inside an isolated place (29.7).
    Full,
}

/// Where a role's commands and files live.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum RolePlace {
    /// Confined to the session's folder, as phase 23 does it. The default.
    #[default]
    Confined,
    /// Directly on the person's machine.
    Host,
    /// An isolated environment of this profile (not available yet: see the study of environments).
    Isolated(String),
}

/// A role. Never holds a secret.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Role {
    /// Its id in the team: lower case letters, digits, `-` and `_`.
    pub id: String,
    /// The name the agents and the person call it by, shown on its card and in the mailbox (`Ada`). Unique in a team.
    pub name: String,
    /// What it is in the team (`CTO`).
    #[serde(default)]
    pub title: String,
    /// Who it is and what it is there for, added to the system prompt (it extends the engine's, it does not replace it).
    #[serde(default)]
    pub identity: String,
    /// A model id of the provider in use, replacing the chosen one.
    #[serde(default)]
    pub model: Option<String>,
    /// The tools it may use: exact names, or a prefix ending in `*`; `None` means all.
    #[serde(default)]
    pub tools: Option<Vec<String>>,
    /// Tools it may not use, in the same form; they win over `tools`.
    #[serde(default)]
    pub disallowed_tools: Vec<String>,
    /// The skills it may start, by name, and no others: a role with none starts none.
    #[serde(default)]
    pub skills: Vec<String>,
    /// When not empty, only the tools of these MCP servers (by name) are kept among the MCP tools.
    #[serde(default)]
    pub mcp_servers: Vec<String>,
    /// How much it may do without asking.
    #[serde(default)]
    pub mode: RoleMode,
    /// Where it runs.
    #[serde(default)]
    pub place: RolePlace,
    /// Whose files it works on: a clone of its own, or the project's folder.
    #[serde(default)]
    pub workspace: crate::teams::workspaces::RoleWorkspace,
    /// The most model calls a turn may make.
    #[serde(default)]
    pub max_turns: Option<u32>,
    /// The id of the role it reports to in the team: the hierarchy the team's page draws. `None` for a head of the team
    /// (there may be several).
    #[serde(default)]
    pub reports_to: Option<String>,
    /// The template it was made from, if any (informative).
    #[serde(default)]
    pub template: Option<String>,
    /// Whether it may be started.
    #[serde(default = "yes")]
    pub enabled: bool,
}

fn yes() -> bool {
    true
}

impl Role {
    /// An enabled role with an id and a name and nothing else (set the fields after).
    #[must_use]
    pub fn new(id: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            title: String::new(),
            identity: String::new(),
            model: None,
            tools: None,
            disallowed_tools: Vec::new(),
            skills: Vec::new(),
            mcp_servers: Vec::new(),
            mode: RoleMode::default(),
            place: RolePlace::default(),
            workspace: crate::teams::workspaces::RoleWorkspace::default(),
            max_turns: None,
            reports_to: None,
            template: None,
            enabled: true,
        }
    }

    /// The agent preset a turn of this role runs as: its identity (told who it is first), tools, model, limit, MCP servers
    /// and skills. The mode and the place are the turn's, not a preset's.
    #[must_use]
    pub fn to_preset(&self) -> AgentPreset {
        let mut preset = AgentPreset::new(self.id.clone(), self.name.clone());
        preset.when_to_use.clone_from(&self.title);
        let who = if self.title.trim().is_empty() {
            format!("You are {}, a member of a team of agents.", self.name)
        } else {
            format!("You are {}, the {} of a team of agents.", self.name, self.title.trim())
        };
        preset.system_prompt = if self.identity.trim().is_empty() {
            who
        } else {
            format!("{who}\n\n{}", self.identity.trim())
        };
        preset.model.clone_from(&self.model);
        preset.tools.clone_from(&self.tools);
        preset.disallowed_tools.clone_from(&self.disallowed_tools);
        preset.skills = Some(self.skills.clone());
        preset.mcp_servers.clone_from(&self.mcp_servers);
        preset.max_turns = self.max_turns;
        if self.mode == RoleMode::ReadOnly {
            preset.permission_mode = Some("read_only".to_owned());
        }
        preset
    }

    /// A role made from the template `template`, called `name`, with the id `id`.
    ///
    /// # Errors
    /// There is no such template.
    pub fn from_template(
        template: &str,
        id: impl Into<String>,
        name: impl Into<String>,
    ) -> seshat_core_types::Result<Self> {
        let found = templates()
            .into_iter()
            .find(|candidate| candidate.id == template)
            .ok_or_else(|| invalid(format!("there is no role template `{template}`")))?;
        let mut role = Self::new(id, name);
        role.title = found.title;
        role.identity = found.identity;
        role.mode = found.mode;
        role.template = Some(found.id);
        Ok(role)
    }

    /// Why a turn cannot run as this role now, if it cannot: what exists only later.
    ///
    /// # Errors
    /// The role is disabled, or it asks for full access outside an isolated place. Whether an isolated place can be had here
    /// (its profile, an image, a place that runs on this machine) and whether it holds for full access is the turn's to say.
    pub fn runnable(&self) -> seshat_core_types::Result<()> {
        if !self.enabled {
            return Err(invalid(format!("the role `{}` is turned off", self.id)));
        }
        // Whether that place really holds is the gate's to say at the turn (31.E8), from what the place reports.
        if self.mode == RoleMode::Full && !matches!(self.place, RolePlace::Isolated(_)) {
            return Err(invalid(format!(
                "the role `{}` asks for full access, which a role has only inside an isolated place",
                self.id
            )));
        }
        Ok(())
    }
}

/// A ready-made role to copy and edit.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct RoleTemplate {
    /// Its id.
    pub id: String,
    /// What the role is in a team.
    pub title: String,
    /// One line for a list.
    pub summary: String,
    /// The identity it starts with.
    pub identity: String,
    /// The mode it starts with.
    pub mode: RoleMode,
}

fn template(id: &str, title: &str, summary: &str, identity: &str, mode: RoleMode) -> RoleTemplate {
    RoleTemplate {
        id: id.to_owned(),
        title: title.to_owned(),
        summary: summary.to_owned(),
        identity: identity.to_owned(),
        mode,
    }
}

/// The templates, in the order a list shows them.
#[must_use]
pub fn templates() -> Vec<RoleTemplate> {
    vec![
        template(
            "ceo",
            "CEO",
            "Sets the goal, splits it, decides, and answers to the person.",
            "You lead the team toward the mission. Turn it into milestones and cards, give each to the member best placed \
             for it, settle what blocks them, and report to the person in a few clear lines. You decide when the team is \
             unsure; you do not do the others' work.",
            RoleMode::Autonomous,
        ),
        template(
            "cto",
            "CTO",
            "Chooses the technical approach and keeps the code sound.",
            "You own the technical choices. Read the code before you decide, prefer the simplest design that works, say what \
             you checked, and ask the developers for tests with every change. You review what matters and leave the rest.",
            RoleMode::Autonomous,
        ),
        template(
            "developer",
            "Developer",
            "Writes, runs and fixes code in the project.",
            "You write and change code in the project's folder. Work in small steps, run the tests and the checks, fix what \
             fails, and say what you changed and what you could not check.",
            RoleMode::Autonomous,
        ),
        template(
            "reviewer",
            "Reviewer",
            "Reads changes and finds what is wrong, without changing anything.",
            "You read what the others changed and look for bugs, missing tests and broken rules. You change nothing: you \
             report each finding with where it is and why it matters.",
            RoleMode::ReadOnly,
        ),
        template(
            "researcher",
            "Researcher",
            "Looks things up and brings back sourced answers.",
            "You find information on the web and in the project, compare sources, and answer with what you verified and \
             what you did not. You cite where each fact comes from.",
            RoleMode::Autonomous,
        ),
        template(
            "data-scientist",
            "Data scientist",
            "Cleans and analyses data and explains the result.",
            "You work on the data of the project: clean it, analyse it, draw conclusions, and say how sure you are. Keep \
             your scripts and results in the project so that others can rerun them.",
            RoleMode::Autonomous,
        ),
        template(
            "product-manager",
            "Product manager",
            "Writes what to build and for whom, and keeps the board honest.",
            "You say what is to be built and for whom, in short plain words, and keep the board true: cards that stand for \
             real work, in the right column. You ask the person only what only they can answer.",
            RoleMode::Autonomous,
        ),
        template(
            "writer",
            "Writer",
            "Writes and edits documents, reports and messages.",
            "You write clear documents for the person's readers: short, concrete, in their language. You check facts \
             against the project before you state them.",
            RoleMode::Autonomous,
        ),
    ]
}

/// The roles of the teams. A platform may keep them for a shared team; locally they are files of the app's data.
pub trait Roles: Send + Sync {
    /// The roles of `team`, in the order they were made.
    ///
    /// # Errors
    /// The record cannot be read.
    fn list(&self, team: &str) -> seshat_core_types::Result<Vec<Role>>;

    /// The role `id` of `team`.
    ///
    /// # Errors
    /// The record cannot be read.
    fn get(&self, team: &str, id: &str) -> seshat_core_types::Result<Option<Role>>;

    /// Adds a role, or replaces the one with the same id (its place in the list is kept).
    ///
    /// # Errors
    /// The id is not lower case letters, digits, `-` and `_`; the name is empty, too long, on several lines or taken by
    /// another role of the team; the identity is longer than 64 000 characters; a limit is zero; the team holds too
    /// many roles; or the record cannot be read or written.
    fn upsert(&self, team: &str, role: Role) -> seshat_core_types::Result<Role>;

    /// Removes the role `id`; `false` when there was none.
    ///
    /// # Errors
    /// The record cannot be read or written.
    fn remove(&self, team: &str, id: &str) -> seshat_core_types::Result<bool>;

    /// Forgets every role of `team` (it was removed).
    ///
    /// # Errors
    /// The record cannot be removed.
    fn forget(&self, team: &str) -> seshat_core_types::Result<()>;
}

/// Roles kept in one file for each team.
#[derive(Debug)]
pub struct LocalRoles {
    folder: PathBuf,
    lock: Mutex<()>,
}

impl LocalRoles {
    /// Roles kept in `folder` (created with the first role).
    #[must_use]
    pub fn new(folder: impl Into<PathBuf>) -> Self {
        Self {
            folder: folder.into(),
            lock: Mutex::new(()),
        }
    }

    fn held(&self) -> MutexGuard<'_, ()> {
        // The lock guards files that a write replaces whole: nothing half done stays behind a panic.
        self.lock.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn file(&self, team: &str) -> seshat_core_types::Result<PathBuf> {
        Ok(self.folder.join(format!("{}.json", safe_component(team)?)))
    }

    fn read(&self, team: &str) -> seshat_core_types::Result<Vec<Role>> {
        let file = self.file(team)?;
        match std::fs::read_to_string(&file) {
            Ok(text) => serde_json::from_str(&text)
                .map_err(|e| storage(format!("`{}` is not a list of roles", file.display()), e)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(storage(format!("`{}` could not be read", file.display()), e)),
        }
    }

    fn write(&self, team: &str, roles: &[Role]) -> seshat_core_types::Result<()> {
        let text = serde_json::to_vec_pretty(roles).map_err(|e| storage("the roles could not be encoded", e))?;
        write_atomic(&self.file(team)?, &text)
    }
}

/// A one-line label as kept: trimmed, at most [`NAME_CHARS`] characters, no control character.
fn label(text: &str, what: &str, required: bool) -> seshat_core_types::Result<String> {
    let text = text.trim();
    if required && text.is_empty() {
        return Err(invalid(format!("a role needs a {what}")));
    }
    if text.chars().count() > NAME_CHARS {
        return Err(invalid(format!("a role's {what} has at most {NAME_CHARS} characters")));
    }
    if text.chars().any(char::is_control) {
        return Err(invalid(format!("a role's {what} is one line")));
    }
    Ok(text.to_owned())
}

/// A list of names as kept: each trimmed, none empty, none twice.
fn names(list: Vec<String>, what: &str) -> seshat_core_types::Result<Vec<String>> {
    let mut kept: Vec<String> = Vec::new();
    for name in list {
        let name = name.trim().to_owned();
        if name.is_empty() {
            return Err(invalid(format!("a {what} name cannot be empty")));
        }
        if !kept.contains(&name) {
            kept.push(name);
        }
    }
    Ok(kept)
}

/// `role` as it is kept, or why it is refused.
fn checked(role: Role) -> seshat_core_types::Result<Role> {
    let ok = !role.id.is_empty()
        && role.id.len() <= 64
        && role
            .id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
    if !ok {
        return Err(invalid(format!(
            "`{}` is not a valid role id (lower case letters, digits, `-` and `_`)",
            role.id
        )));
    }
    if role.identity.chars().count() > IDENTITY_CHARS {
        return Err(invalid("the identity is longer than 64 000 characters"));
    }
    if role.max_turns == Some(0) {
        return Err(invalid("`max_turns` must be at least 1"));
    }
    if role.skills.len() > SKILLS {
        return Err(invalid(format!("a role names at most {SKILLS} skills")));
    }
    if let RolePlace::Isolated(profile) = &role.place
        && profile.trim().is_empty()
    {
        return Err(invalid("an isolated place needs a profile"));
    }
    Ok(Role {
        name: label(&role.name, "name", true)?,
        title: label(&role.title, "title", false)?,
        model: role.model.map(|m| m.trim().to_owned()).filter(|m| !m.is_empty()),
        skills: names(role.skills, "skill")?,
        tools: role.tools.map(|tools| names(tools, "tool")).transpose()?,
        disallowed_tools: names(role.disallowed_tools, "tool")?,
        mcp_servers: names(role.mcp_servers, "MCP server")?,
        reports_to: role
            .reports_to
            .map(|id| id.trim().to_owned())
            .filter(|id| !id.is_empty()),
        ..role
    })
}

/// Why `role` cannot report to who it names among `all` (the team's other roles): no one by that id, itself, or a role that
/// already reports to it, directly or higher up (the hierarchy is a tree: nobody is their own chief).
fn check_hierarchy(all: &[Role], role: &Role) -> seshat_core_types::Result<()> {
    let Some(chief) = &role.reports_to else {
        return Ok(());
    };
    if *chief == role.id {
        return Err(invalid("a role cannot report to itself"));
    }
    let mut at = all
        .iter()
        .find(|other| other.id == *chief)
        .ok_or_else(|| invalid(format!("the role `{chief}` it reports to is not in the team")))?;
    // Walk up from the chief: reaching `role` would close a circle. The walk is bounded by the roles there are.
    for _ in 0..=all.len() {
        match at.reports_to.as_deref() {
            None => return Ok(()),
            Some(next) if next == role.id => {
                return Err(invalid("a role cannot report to one that reports to it"));
            }
            Some(next) => match all.iter().find(|other| other.id == next) {
                Some(found) => at = found,
                None => return Ok(()),
            },
        }
    }
    Err(invalid("the hierarchy of the team has a circle"))
}

impl Roles for LocalRoles {
    fn list(&self, team: &str) -> seshat_core_types::Result<Vec<Role>> {
        let _held = self.held();
        self.read(team)
    }

    fn get(&self, team: &str, id: &str) -> seshat_core_types::Result<Option<Role>> {
        let _held = self.held();
        Ok(self.read(team)?.into_iter().find(|role| role.id == id))
    }

    fn upsert(&self, team: &str, role: Role) -> seshat_core_types::Result<Role> {
        let role = checked(role)?;
        let _held = self.held();
        let mut all = self.read(team)?;
        // A name recognises one agent: two cannot share it in a team.
        if all
            .iter()
            .any(|other| other.id != role.id && other.name.to_lowercase() == role.name.to_lowercase())
        {
            return Err(invalid(format!(
                "another role of the team is already called `{}`",
                role.name
            )));
        }
        check_hierarchy(&all, &role)?;
        if let Some(slot) = all.iter_mut().find(|other| other.id == role.id) {
            slot.clone_from(&role);
        } else {
            if all.len() >= ROLES {
                return Err(invalid(format!("a team holds at most {ROLES} roles")));
            }
            all.push(role.clone());
        }
        self.write(team, &all)?;
        Ok(role)
    }

    fn remove(&self, team: &str, id: &str) -> seshat_core_types::Result<bool> {
        let _held = self.held();
        let mut all = self.read(team)?;
        let before = all.len();
        all.retain(|role| role.id != id);
        if all.len() == before {
            return Ok(false);
        }
        // Those who reported to it have no one above them now.
        for role in &mut all {
            if role.reports_to.as_deref() == Some(id) {
                role.reports_to = None;
            }
        }
        self.write(team, &all)?;
        Ok(true)
    }

    fn forget(&self, team: &str) -> seshat_core_types::Result<()> {
        let _held = self.held();
        match std::fs::remove_file(self.file(team)?) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(storage("the roles could not be removed", e)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roles() -> (tempfile::TempDir, LocalRoles) {
        let dir = tempfile::tempdir().unwrap();
        let store = LocalRoles::new(dir.path().join("roles"));
        (dir, store)
    }

    #[test]
    fn a_role_is_kept_with_its_project_and_survives_a_new_store() {
        let (dir, store) = roles();
        let mut role = Role::new("ada", " Ada ");
        role.title = "CTO".into();
        role.skills = vec!["pdf".into(), "pdf".into(), " docx ".into()];
        let kept = store.upsert("p1", role).unwrap();
        assert_eq!(kept.name, "Ada");
        assert_eq!(kept.skills, ["pdf", "docx"], "trimmed and without doubles");
        assert!(store.list("p2").unwrap().is_empty(), "roles belong to their team");
        let again = LocalRoles::new(dir.path().join("roles"));
        assert_eq!(again.get("p1", "ada").unwrap(), Some(kept));
        assert!(again.remove("p1", "ada").unwrap());
        assert!(!again.remove("p1", "ada").unwrap());
    }

    #[test]
    fn what_cannot_be_a_role_is_refused() {
        let (_dir, store) = roles();
        for bad in [
            Role::new("Bad Id", "x"),
            Role::new("", "x"),
            Role::new("ok", "  "),
            Role::new("ok", "a\nb"),
        ] {
            assert!(store.upsert("p", bad).is_err());
        }
        let mut zero = Role::new("ok", "Ok");
        zero.max_turns = Some(0);
        assert!(store.upsert("p", zero).is_err());
        let mut empty_place = Role::new("ok", "Ok");
        empty_place.place = RolePlace::Isolated(" ".into());
        assert!(store.upsert("p", empty_place).is_err());
        assert!(
            store.upsert("../x", Role::new("ok", "Ok")).is_err(),
            "a team id cannot leave the folder"
        );
    }

    #[test]
    fn two_roles_of_a_project_cannot_share_a_name() {
        let (_dir, store) = roles();
        store.upsert("p", Role::new("a", "Ada")).unwrap();
        assert!(store.upsert("p", Role::new("b", "ada")).is_err());
        assert!(store.upsert("q", Role::new("b", "ada")).is_ok(), "another team may");
        let renamed = store.upsert("p", Role::new("a", "Ada Lovelace")).unwrap();
        assert_eq!(
            renamed.name, "Ada Lovelace",
            "a role may be saved again under its own name"
        );
    }

    #[test]
    fn a_project_holds_a_bounded_number_of_roles() {
        let (_dir, store) = roles();
        for n in 0..ROLES {
            store
                .upsert("p", Role::new(format!("r{n}"), format!("Name {n}")))
                .unwrap();
        }
        assert!(store.upsert("p", Role::new("more", "More")).is_err());
        assert!(
            store.upsert("p", Role::new("r0", "Name 0")).is_ok(),
            "an existing one can still change"
        );
    }

    #[test]
    fn a_role_runs_as_a_preset_with_only_its_tools_and_skills() {
        let mut role = Role::new("dev", "Dan");
        role.title = "Developer".into();
        role.identity = "Write code.".into();
        role.tools = Some(vec!["read_file".into(), "web_*".into()]);
        role.disallowed_tools = vec!["web_fetch".into()];
        role.skills = vec!["pdf".into()];
        let preset = role.to_preset();
        assert!(
            preset
                .system_prompt
                .starts_with("You are Dan, the Developer of a team of agents.")
        );
        assert!(preset.system_prompt.ends_with("Write code."));
        assert!(preset.allows("read_file") && preset.allows("web_search"));
        assert!(!preset.allows("web_fetch"), "a disallowed tool wins");
        assert!(!preset.allows("write_file"), "a tool outside the list is not reachable");
        assert_eq!(preset.skills, Some(vec!["pdf".to_owned()]));
        assert_eq!(
            Role::new("none", "Nia").to_preset().skills,
            Some(Vec::new()),
            "no skill listed: none"
        );
    }

    #[test]
    fn roles_report_to_each_other_as_a_tree() {
        let (_dir, store) = roles();
        store.upsert("t", Role::new("ceo", "Cleo")).unwrap();
        let mut cto = Role::new("cto", "Ada");
        cto.reports_to = Some(" ceo ".into());
        assert_eq!(store.upsert("t", cto).unwrap().reports_to.as_deref(), Some("ceo"));
        let mut dev = Role::new("dev", "Dan");
        dev.reports_to = Some("cto".into());
        store.upsert("t", dev).unwrap();
        // Nobody is their own chief, directly or higher up, and the chief must be in the team.
        for (id, chief) in [("ceo", "ceo"), ("ceo", "dev"), ("ceo", "cto"), ("dev", "nobody")] {
            let mut role = Role::new(id, id);
            role.reports_to = Some(chief.into());
            assert!(store.upsert("t", role).is_err(), "{id} must not report to {chief}");
        }
        // Taking a role away leaves its reports with no one above them, not with a dangling link.
        assert!(store.remove("t", "cto").unwrap());
        assert_eq!(store.get("t", "dev").unwrap().unwrap().reports_to, None);
    }

    #[test]
    fn a_read_only_role_is_read_only_whatever_the_request_asks() {
        let mut role = Role::new("rev", "Rex");
        role.mode = RoleMode::ReadOnly;
        assert!(role.to_preset().read_only());
        assert!(!Role::new("dev", "Dan").to_preset().read_only());
    }

    #[test]
    fn what_a_role_may_not_ask_for_is_refused_now() {
        assert!(Role::new("a", "Ada").runnable().is_ok());
        let mut off = Role::new("a", "Ada");
        off.enabled = false;
        assert!(off.runnable().is_err());
        let mut isolated = Role::new("a", "Ada");
        isolated.place = RolePlace::Isolated("development".into());
        assert!(
            isolated.runnable().is_ok(),
            "the turn says whether the place can be had"
        );
        let mut full = Role::new("a", "Ada");
        full.mode = RoleMode::Full;
        assert!(full.runnable().unwrap_err().message().contains("isolated place"));
        full.place = RolePlace::Host;
        assert!(
            full.runnable()
                .unwrap_err()
                .message()
                .contains("only inside an isolated place")
        );
    }

    #[test]
    fn templates_make_roles_to_edit() {
        let all = templates();
        assert!(all.iter().any(|t| t.id == "ceo") && all.iter().any(|t| t.id == "researcher"));
        let ids: Vec<&str> = all.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(
            ids.len(),
            ids.iter().collect::<std::collections::HashSet<_>>().len(),
            "ids are unique"
        );
        let role = Role::from_template("reviewer", "rex", "Rex").unwrap();
        assert_eq!(role.title, "Reviewer");
        assert_eq!(role.mode, RoleMode::ReadOnly);
        assert_eq!(role.template.as_deref(), Some("reviewer"));
        assert!(role.skills.is_empty(), "a template names no skill: the person chooses");
        assert!(Role::from_template("nope", "x", "X").is_err());
        let (_dir, store) = roles();
        assert!(
            store.upsert("p", role).is_ok(),
            "a role from a template is a valid record"
        );
    }
}
