//! Skills: which folders are searched, which skills are turned off, and what a turn is given.
//!
//! Three kinds of folder, searched in this order (a name found again is kept from the earlier one): the host's own
//! `skills` folder; the folders configured (the command line's: all their skills are used); and the **sources** the
//! person reviewed in the app (Claude Code's folder, Codex's, a folder of their own), of which only the skills they
//! validated are used: a source gives nothing until then, and a skill added to it later is not taken in by itself.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use seshat_agent_skills::SkillSet;

use crate::store::settings::SettingsStore;
use crate::util::invalid;
use crate::web::search::EnvLookup;

const SKILLS: &str = "skills";
const SOURCES: &str = "skill_sources";

/// The source of Claude Code's skills (`CLAUDE_CONFIG_DIR`, else `~/.claude`, with a `skills` folder).
pub const CLAUDE_CODE: &str = "claude_code";
/// The source of Codex's skills (`CODEX_HOME`, else `~/.codex`, with a `skills` folder).
pub const CODEX: &str = "codex";

/// The sources the person reviewed: the folders they added, and by source (a tool's id or a folder) the names of the
/// skills they validated. A source with none gives nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct SkillSources {
    /// The folders of skills the person added (absolute, existing when added).
    #[serde(default)]
    pub folders: Vec<PathBuf>,
    /// By source, the skills validated from it.
    #[serde(default)]
    pub selection: BTreeMap<String, Vec<String>>,
}

/// A skill found in a source, for the person to review.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ScannedSkill {
    /// Its name.
    pub name: String,
    /// How it reads (the name after a `namespace:`).
    pub title: String,
    /// What it is for.
    pub description: String,
    /// Whether it is checked: what the person validated before, else everything but the flagged ones.
    pub selected: bool,
    /// Why it is unchecked by default: it is made for another tool's own apps.
    pub flag: Option<&'static str>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Stored {
    #[serde(default)]
    folders: Vec<PathBuf>,
    #[serde(default)]
    disabled: Vec<String>,
}

/// A skill as a listing shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct SkillInfo {
    /// Its name.
    pub name: String,
    /// What it is for and when to use it.
    pub description: String,
    /// Its `SKILL.md`.
    pub file: PathBuf,
    /// Whether it is on: a turn only offers the skills that are.
    pub enabled: bool,
    /// Where it comes from: `local` (the host's folder or a configured one), `claudeCode`, `codex`, `localFolder`,
    /// `repository` (an installed skill repository).
    pub source: &'static str,
}

/// The skills of a host.
#[derive(Clone, Copy)]
pub struct Skills<'a> {
    settings: &'a SettingsStore,
    default_folder: &'a Path,
    env: &'a EnvLookup,
    /// Where the installed skill repositories are (14.10d2).
    repos: &'a Path,
}

impl std::fmt::Debug for Skills<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Skills").finish_non_exhaustive()
    }
}

impl<'a> Skills<'a> {
    pub(crate) fn new(
        settings: &'a SettingsStore,
        default_folder: &'a Path,
        env: &'a EnvLookup,
        repos: &'a Path,
    ) -> Self {
        Self {
            settings,
            default_folder,
            env,
            repos,
        }
    }

    fn stored(&self) -> seshat_core_types::Result<Stored> {
        Ok(self.settings.get(SKILLS)?.unwrap_or_default())
    }

    /// The folders searched: the host's own `skills` folder first, then the ones added.
    ///
    /// # Errors
    /// The settings cannot be read.
    pub fn folders(&self) -> seshat_core_types::Result<Vec<PathBuf>> {
        let mut folders = vec![self.default_folder.to_path_buf()];
        folders.extend(self.stored()?.folders);
        Ok(folders)
    }

    /// Sets the folders added to the host's own.
    ///
    /// # Errors
    /// A path is empty, or the settings cannot be written.
    pub fn set_folders(&self, folders: &[PathBuf]) -> seshat_core_types::Result<()> {
        if folders.iter().any(|f| f.as_os_str().is_empty()) {
            return Err(invalid("a skills folder cannot be empty"));
        }
        let mut stored = self.stored()?;
        stored.folders = folders.to_vec();
        self.settings.set(SKILLS, &stored)
    }

    /// Turns a skill on or off.
    ///
    /// # Errors
    /// The name is empty, or the settings cannot be written.
    pub fn set_enabled(&self, name: &str, enabled: bool) -> seshat_core_types::Result<()> {
        let name = name.trim();
        if name.is_empty() {
            return Err(invalid("a skill needs a name"));
        }
        let mut stored = self.stored()?;
        stored.disabled.retain(|n| n != name);
        if !enabled {
            stored.disabled.push(name.to_owned());
        }
        self.settings.set(SKILLS, &stored)
    }

    /// Every skill found, the disabled ones too, and the problems met reading the folders: each file left out and why.
    ///
    /// # Errors
    /// The settings cannot be read.
    pub fn list(&self) -> seshat_core_types::Result<(Vec<SkillInfo>, Vec<seshat_agent_skills::Problem>)> {
        let (set, problems, origins) = self.available()?;
        let disabled = self.stored()?.disabled;
        let infos = set
            .iter()
            .map(|skill| SkillInfo {
                name: skill.name.clone(),
                description: skill.description.clone(),
                file: skill.file(),
                enabled: !disabled.contains(&skill.name),
                source: origins.get(&skill.name).copied().unwrap_or("local"),
            })
            .collect();
        Ok((infos, problems))
    }

    /// The skills that may be used, the disabled ones too: the host's folder, the configured folders, and each
    /// source's validated skills (a name found again is kept from the earlier folder); and by name where those of the
    /// sources come from.
    fn available(
        &self,
    ) -> seshat_core_types::Result<(
        SkillSet,
        Vec<seshat_agent_skills::Problem>,
        BTreeMap<String, &'static str>,
    )> {
        let sources = self.sources()?;
        let mut reviewed: Vec<(PathBuf, &'static str, Vec<String>)> = Vec::new();
        for (key, label) in [(CLAUDE_CODE, "claudeCode"), (CODEX, "codex")] {
            if let (Some(folder), Some(names)) = (self.tool_folder(key), sources.selection.get(key)) {
                reviewed.push((folder, label, names.clone()));
            }
        }
        for folder in &sources.folders {
            if let Some(names) = sources.selection.get(&key_of(folder)) {
                reviewed.push((folder.clone(), "localFolder", names.clone()));
            }
        }
        let configured_roots = self.folders()?;
        let mut roots = configured_roots.clone();
        roots.extend(reviewed.iter().map(|(folder, _, _)| folder.clone()));
        // The installed skill repositories come after: a name the person's own folders use is kept from them.
        let repos: Vec<PathBuf> = std::fs::read_dir(self.repos)
            .map(|entries| {
                entries
                    .filter_map(Result::ok)
                    .map(|entry| entry.path())
                    .filter(|path| path.is_dir())
                    .collect()
            })
            .unwrap_or_default();
        // Each chosen skill's own folder: a skill left out (not chosen, or its repository waiting) is never read, so it
        // can never take the name of another repository's skill.
        for repo in &repos {
            roots.extend(
                crate::extensions::skill_repos::offered(repo)
                    .iter()
                    .map(|skill| skill.dir.clone()),
            );
        }
        let (mut set, problems) = SkillSet::discover(&roots);
        // A repository's skills start with the environment made for them, so their scripts never use the machine's own.
        for repo in &repos {
            if let Some(note) = crate::extensions::skill_repos::environment_note(repo) {
                let names: Vec<String> = set
                    .iter()
                    .filter(|skill| skill.dir.starts_with(repo))
                    .map(|skill| skill.name.clone())
                    .collect();
                for name in names {
                    set = set.with_preamble(&name, note.clone());
                }
            }
        }
        // A skill kept from a source and not validated there is left out; one of the host's own folders is not.
        let mut unchosen = Vec::new();
        let mut origins = BTreeMap::new();
        for skill in set.iter() {
            if repos.iter().any(|repo| skill.dir.starts_with(repo)) {
                origins.insert(skill.name.clone(), "repository");
                continue;
            }
            let from = reviewed
                .iter()
                .find(|(folder, _, _)| skill.dir.starts_with(folder) || same(&skill.dir, folder));
            let configured = configured_roots.iter().any(|folder| skill.dir.starts_with(folder));
            if let (Some((_, label, names)), false) = (from, configured) {
                if names.contains(&skill.name) {
                    origins.insert(skill.name.clone(), *label);
                } else {
                    unchosen.push(skill.name.clone());
                }
            }
        }
        Ok((set.without(unchosen), problems, origins))
    }

    /// Deletes a skill the host keeps in its own `skills` folder, its folder with it; `false` when there is no such
    /// skill. A skill of a folder the person added is theirs, and is never deleted from here.
    ///
    /// # Errors
    /// The skill is not in the host's own folder, or its folder cannot be removed, or the settings cannot be written.
    pub fn delete(&self, name: &str) -> seshat_core_types::Result<bool> {
        let (found, _problems) = self.list()?;
        let Some(skill) = found.iter().find(|skill| skill.name == name) else {
            return Ok(false);
        };
        let Some(folder) = skill.file.parent() else {
            return Ok(false);
        };
        let own = std::fs::canonicalize(self.default_folder).ok();
        let its = std::fs::canonicalize(folder).ok();
        let inside = matches!((&own, &its), (Some(own), Some(its)) if its.starts_with(own) && its != own);
        if !inside {
            return Err(invalid(format!(
                "the skill `{name}` is in a folder you added ({}): remove it there, or remove that folder from the \
                 sources",
                folder.display()
            )));
        }
        std::fs::remove_dir_all(folder)
            .map_err(|e| crate::util::storage("the skill's folder could not be removed", e))?;
        let mut stored = self.stored()?;
        stored.disabled.retain(|n| n != name);
        self.settings.set(SKILLS, &stored)?;
        Ok(true)
    }

    /// The skills found in one folder, whether the host searches it or not (a source the person looks at before using
    /// it): name and description, by name.
    #[must_use]
    pub fn found_in(folder: &Path) -> Vec<(String, String)> {
        let (set, _problems) = SkillSet::discover(&[folder.to_path_buf()]);
        let mut found: Vec<(String, String)> = set
            .iter()
            .map(|skill| (skill.name.clone(), skill.description.clone()))
            .collect();
        found.sort();
        found
    }

    /// The skills a turn offers: found again now, without the disabled ones.
    pub(crate) fn active_set(&self) -> seshat_core_types::Result<SkillSet> {
        let (set, _problems, _origins) = self.available()?;
        Ok(set.without(self.stored()?.disabled))
    }

    /// The folder of a tool's skills (`claude_code`, `codex`), from its own variable else the home folder.
    #[must_use]
    pub fn tool_folder(&self, id: &str) -> Option<PathBuf> {
        let (variable, folder) = match id {
            CLAUDE_CODE => ("CLAUDE_CONFIG_DIR", ".claude"),
            CODEX => ("CODEX_HOME", ".codex"),
            _ => return None,
        };
        if let Some(dir) = (self.env)(variable).filter(|dir| !dir.trim().is_empty()) {
            return Some(PathBuf::from(dir.trim()).join("skills"));
        }
        let home = (self.env)("USERPROFILE")
            .or_else(|| (self.env)("HOME"))
            .filter(|home| !home.trim().is_empty())?;
        Some(PathBuf::from(home).join(folder).join("skills"))
    }

    /// The folder a source names: a tool's id, else the folder itself.
    #[must_use]
    pub fn source_folder(&self, key: &str) -> Option<PathBuf> {
        match key {
            CLAUDE_CODE | CODEX => self.tool_folder(key),
            folder => Some(PathBuf::from(folder.trim())).filter(|folder| !folder.as_os_str().is_empty()),
        }
    }

    /// The sources the person reviewed.
    ///
    /// # Errors
    /// The settings cannot be read.
    pub fn sources(&self) -> seshat_core_types::Result<SkillSources> {
        Ok(self.settings.get(SOURCES)?.unwrap_or_default())
    }

    /// Keeps the sources: each folder must be a full path to a folder that exists; the validated names are kept by
    /// source, without blanks or repeats; what was validated for a source no longer there is dropped.
    ///
    /// # Errors
    /// A folder is not a full path or does not exist, or the settings cannot be written.
    pub fn set_sources(&self, sources: &SkillSources) -> seshat_core_types::Result<SkillSources> {
        let mut folders: Vec<PathBuf> = Vec::new();
        for folder in &sources.folders {
            if !folder.is_absolute() {
                return Err(invalid(format!("`{}` is not a full path", folder.display())));
            }
            if !folder.is_dir() {
                return Err(invalid(format!("{} is not a folder that exists", folder.display())));
            }
            if !folders.iter().any(|kept| same(kept, folder)) {
                folders.push(folder.clone());
            }
        }
        let known =
            |key: &str| key == CLAUDE_CODE || key == CODEX || folders.iter().any(|folder| key_of(folder) == key);
        let selection = sources
            .selection
            .iter()
            .filter(|(key, _)| known(key))
            .filter_map(|(key, names)| {
                let mut names: Vec<String> = names
                    .iter()
                    .map(|name| name.trim().to_owned())
                    .filter(|name| !name.is_empty())
                    .collect();
                names.sort();
                names.dedup();
                (!names.is_empty()).then(|| (key.clone(), names))
            })
            .collect();
        let kept = SkillSources { folders, selection };
        self.settings.set(SOURCES, &kept)?;
        Ok(kept)
    }

    /// What a source holds, for the person to review: what they validated before, or for a first look everything
    /// but the skills made for another tool's own apps.
    ///
    /// # Errors
    /// The source is not a tool's nor a folder added, or its folder does not exist, or the settings cannot be read.
    pub fn scan(&self, key: &str) -> seshat_core_types::Result<Vec<ScannedSkill>> {
        let sources = self.sources()?;
        if !(key == CLAUDE_CODE || key == CODEX || sources.folders.iter().any(|folder| key_of(folder) == key)) {
            return Err(invalid(format!("`{key}` is not a skill source: add the folder first")));
        }
        let folder = self
            .source_folder(key)
            .filter(|folder| folder.is_dir())
            .ok_or_else(|| invalid(format!("the folder of `{key}` does not exist")))?;
        let before = sources.selection.get(key);
        let (set, _problems) = SkillSet::discover(&[folder]);
        let mut found: Vec<ScannedSkill> = set
            .iter()
            .map(|skill| {
                let body = skill.instructions().unwrap_or_default();
                let flag = tool_specific(&skill.name, &format!("{}\n{body}", skill.description));
                let selected = before.map_or(flag.is_none(), |names| names.contains(&skill.name));
                ScannedSkill {
                    name: skill.name.clone(),
                    title: skill.name.rsplit(':').next().unwrap_or(&skill.name).to_owned(),
                    description: skill.description.clone(),
                    selected,
                    flag,
                }
            })
            .collect();
        found.sort_by(|a, b| a.title.cmp(&b.title).then_with(|| a.name.cmp(&b.name)));
        Ok(found)
    }
}

/// A folder as a source's key.
fn key_of(folder: &Path) -> String {
    folder.display().to_string()
}

/// Whether two paths are the same folder (as written, or once resolved).
fn same(a: &Path, b: &Path) -> bool {
    a == b || matches!((std::fs::canonicalize(a), std::fs::canonicalize(b)), (Ok(a), Ok(b)) if a == b)
}

/// Why a skill only makes sense inside the tool it comes from, or `None` when it looks general: it calls another
/// app's connector tools, needs Claude's own apps, expects their sandbox folders, or is a copy Claude keeps of a
/// claude.ai skill. Mentions such as `CLAUDE.md` or "Claude Code" are not enough: many shared skills carry them and
/// work anywhere.
fn tool_specific(name: &str, text: &str) -> Option<&'static str> {
    if name.starts_with("synced:") {
        return Some("a copy of a claude.ai account skill, managed by Claude");
    }
    let connector = text.match_indices("mcp__").any(|(at, found)| {
        text[at + found.len()..]
            .chars()
            .next()
            .is_some_and(|next| next.is_ascii_alphanumeric())
    });
    if connector {
        return Some("calls the connector tools of another app (mcp__...)");
    }
    let lower = text.to_lowercase();
    let cowork = lower.split(|c: char| !c.is_alphanumeric()).any(|word| word == "cowork");
    if cowork
        || ["claude in chrome", "claude.ai", "claude desktop"]
            .iter()
            .any(|app| lower.contains(app))
    {
        return Some("needs Claude's own apps");
    }
    if ["/mnt/skills", "/mnt/user-data", "/mnt/outputs"]
        .iter()
        .any(|folder| text.contains(folder))
    {
        return Some("expects the sandbox folders of Claude's apps");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::tool_specific;

    #[test]
    fn skills_made_for_another_tools_apps_are_flagged_and_general_ones_are_not() {
        assert!(tool_specific("deck", "Calls mcp__slides__create to make it.").is_some());
        assert!(tool_specific("deck", "Open it in Claude Desktop.").is_some());
        assert!(tool_specific("deck", "Works with claude.ai projects.").is_some());
        assert!(tool_specific("deck", "Used in Cowork sessions.").is_some());
        assert!(tool_specific("deck", "Write the result to /mnt/outputs/deck.pptx.").is_some());
        assert!(tool_specific("synced:deck", "General.").is_some());
        assert_eq!(
            tool_specific("deck", "Read CLAUDE.md first, as Claude Code does."),
            None
        );
        assert_eq!(
            tool_specific("deck", "A coworker may review it; mcp__ alone names nothing."),
            None
        );
    }
}
