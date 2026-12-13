//! The platform traits: what `SeshatOS` will provide as SDKs, and their local implementations (ADR 0008).
//!
//! The host talks to these three seams only; nothing else in it knows whether a user, a workspace or a project comes
//! from a login, a folder or an organization.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use seshat_agent_loop::session::SessionId;

use crate::util::{invalid, new_id, safe_component, storage, write_atomic};

/// Who is using the host.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct User {
    /// A stable id.
    pub id: String,
    /// A name to show.
    pub name: String,
}

/// The user of this host.
pub trait Identity: Send + Sync {
    /// The current user: always there locally.
    fn current(&self) -> User;
}

/// The one user of a local host: the operating system's.
#[derive(Clone, Debug)]
pub struct LocalIdentity {
    user: User,
}

impl LocalIdentity {
    /// The operating system's user (`USERNAME` or `USER`), or `local` when neither is set.
    #[must_use]
    pub fn from_environment() -> Self {
        let name = std::env::var("USERNAME")
            .or_else(|_| std::env::var("USER"))
            .ok()
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| "local".to_owned());
        Self::named(name)
    }

    /// A user called `name` (its id is `local`).
    #[must_use]
    pub fn named(name: impl Into<String>) -> Self {
        Self {
            user: User {
                id: "local".to_owned(),
                name: name.into(),
            },
        }
    }
}

impl Identity for LocalIdentity {
    fn current(&self) -> User {
        self.user.clone()
    }
}

/// The working folders of sessions.
pub trait Workspace: Send + Sync {
    /// The folder of `session`, created when it is not there yet.
    ///
    /// # Errors
    /// The id is not a plain id, or the folder cannot be created.
    fn session_dir(&self, session: &SessionId) -> seshat_core_types::Result<PathBuf>;

    /// Deletes the folder of `session` and what is in it; `false` when there was none.
    ///
    /// # Errors
    /// The id is not a plain id, or the folder cannot be deleted.
    fn remove(&self, session: &SessionId) -> seshat_core_types::Result<bool>;

    /// Every session folder with the time it was last modified.
    ///
    /// # Errors
    /// The root cannot be read.
    fn list(&self) -> seshat_core_types::Result<Vec<(String, SystemTime)>>;
}

/// Session folders under one root: `<root>/<session id>`.
#[derive(Clone, Debug)]
pub struct LocalWorkspace {
    root: PathBuf,
}

impl LocalWorkspace {
    /// Workspaces under `root` (created on first use).
    #[must_use]
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }
}

impl Workspace for LocalWorkspace {
    fn session_dir(&self, session: &SessionId) -> seshat_core_types::Result<PathBuf> {
        let dir = self.root.join(safe_component(session.as_str())?);
        std::fs::create_dir_all(&dir).map_err(|e| storage(format!("`{}` could not be created", dir.display()), e))?;
        Ok(dir)
    }

    fn remove(&self, session: &SessionId) -> seshat_core_types::Result<bool> {
        let dir = self.root.join(safe_component(session.as_str())?);
        if !dir.is_dir() {
            return Ok(false);
        }
        std::fs::remove_dir_all(&dir).map_err(|e| storage(format!("`{}` could not be deleted", dir.display()), e))?;
        Ok(true)
    }

    fn list(&self) -> seshat_core_types::Result<Vec<(String, SystemTime)>> {
        let Ok(entries) = std::fs::read_dir(&self.root) else {
            return Ok(Vec::new());
        };
        let mut found = Vec::new();
        for entry in entries.flatten() {
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_dir()
                && let (Some(name), Ok(modified)) = (entry.file_name().to_str().map(str::to_owned), meta.modified())
            {
                found.push((name, modified));
            }
        }
        Ok(found)
    }
}

/// A project: a place a person works in, which sessions can belong to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Project {
    /// A stable id.
    pub id: String,
    /// A name to show.
    pub name: String,
    /// Its folder.
    pub path: PathBuf,
    /// What it is for, in the person's words (14.9h).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// Words to find it by.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// The colour of its tile, one of [`PROJECT_COLORS`]; none takes one from its path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Shown first.
    #[serde(default, skip_serializing_if = "is_false")]
    pub pinned: bool,
    /// Put away: out of the list until restored.
    #[serde(default, skip_serializing_if = "is_false")]
    pub archived: bool,
    /// The checks the person confirmed (14.20b), run by the host when an agent asks; `None` until they confirm some
    /// (an empty list is a choice).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checks: Option<Vec<seshat_tools_process::checks::Check>>,
}

#[allow(clippy::trivially_copy_pass_by_ref)] // serde's `skip_serializing_if` passes a reference.
fn is_false(value: &bool) -> bool {
    !value
}

/// The colours a project's tile can take (the Projects page's own).
pub const PROJECT_COLORS: [&str; 6] = ["orange", "blue", "purple", "green", "yellow", "gray"];

/// The most tags a project keeps, and the longest one.
const MAX_TAGS: usize = 20;
const MAX_TAG_CHARS: usize = 40;

/// What changes in a project: each field left `None` stays as it is. It reads from the JSON of a request.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct ProjectChange {
    /// A new name, never empty.
    pub name: Option<String>,
    /// A new description (empty clears it).
    pub description: Option<String>,
    /// The new tags: trimmed, empty ones and repeats dropped.
    pub tags: Option<Vec<String>>,
    /// A new colour, one of [`PROJECT_COLORS`] (empty goes back to the one from its path).
    pub color: Option<String>,
    /// Pinned or not.
    pub pinned: Option<bool>,
    /// Archived or not.
    pub archived: Option<bool>,
    /// The confirmed checks (14.20b): at most 20, names unique, commands not empty.
    pub checks: Option<Vec<seshat_tools_process::checks::Check>>,
}

impl ProjectChange {
    /// Applies the change to `project`.
    ///
    /// # Errors
    /// An empty name, an unknown colour, or a tag longer than 40 characters; `project` is then left as it was.
    pub fn apply(self, project: &mut Project) -> seshat_core_types::Result<()> {
        let name = match self.name {
            Some(name) if name.trim().is_empty() => return Err(invalid("a project's name cannot be empty")),
            Some(name) => Some(name.trim().to_owned()),
            None => None,
        };
        let color = match self.color.as_deref().map(str::trim) {
            Some("") => Some(None),
            Some(color) if PROJECT_COLORS.contains(&color) => Some(Some(color.to_owned())),
            Some(color) => return Err(invalid(format!("`{color}` is not a project colour"))),
            None => None,
        };
        let tags = match self.tags {
            Some(tags) => Some(clean_tags(tags)?),
            None => None,
        };
        let checks = match self.checks {
            Some(checks) => Some(seshat_tools_process::checks::validate(checks).map_err(invalid)?),
            None => None,
        };
        if let Some(name) = name {
            project.name = name;
        }
        if let Some(description) = self.description {
            description.trim().clone_into(&mut project.description);
        }
        if let Some(tags) = tags {
            project.tags = tags;
        }
        if let Some(color) = color {
            project.color = color;
        }
        if let Some(pinned) = self.pinned {
            project.pinned = pinned;
        }
        if let Some(archived) = self.archived {
            project.archived = archived;
        }
        if let Some(checks) = checks {
            project.checks = Some(checks);
        }
        Ok(())
    }
}

fn clean_tags(tags: Vec<String>) -> seshat_core_types::Result<Vec<String>> {
    let mut kept: Vec<String> = Vec::new();
    for tag in tags {
        let tag = tag.trim();
        if tag.is_empty() || kept.iter().any(|t| t.eq_ignore_ascii_case(tag)) {
            continue;
        }
        if tag.chars().count() > MAX_TAG_CHARS {
            return Err(invalid(format!("a tag is at most {MAX_TAG_CHARS} characters")));
        }
        kept.push(tag.to_owned());
    }
    if kept.len() > MAX_TAGS {
        return Err(invalid(format!("a project has at most {MAX_TAGS} tags")));
    }
    Ok(kept)
}

/// The projects of the user. `SeshatOS` will own them for an organization; locally they are registered folders.
pub trait Projects: Send + Sync {
    /// Every project, in the order they were added.
    ///
    /// # Errors
    /// The record cannot be read.
    fn list(&self) -> seshat_core_types::Result<Vec<Project>>;

    /// The project `id`.
    ///
    /// # Errors
    /// The record cannot be read.
    fn get(&self, id: &str) -> seshat_core_types::Result<Option<Project>> {
        Ok(self.list()?.into_iter().find(|p| p.id == id))
    }

    /// Registers the folder `path` as a project called `name`; the project already registered for that folder is
    /// returned unchanged.
    ///
    /// # Errors
    /// The path is not a folder, or the record cannot be written.
    fn add(&self, name: &str, path: &Path) -> seshat_core_types::Result<Project>;

    /// Changes the project `id`; `None` when there is none.
    ///
    /// # Errors
    /// The change is refused (see [`ProjectChange::apply`]), or the record cannot be written.
    fn update(&self, id: &str, change: ProjectChange) -> seshat_core_types::Result<Option<Project>>;

    /// Forgets the project `id` (its folder is left alone); `false` when there was none.
    ///
    /// # Errors
    /// The record cannot be written.
    fn remove(&self, id: &str) -> seshat_core_types::Result<bool>;
}

/// Projects kept in a JSON file.
#[derive(Debug)]
pub struct LocalProjects {
    file: PathBuf,
    lock: Mutex<()>,
}

impl LocalProjects {
    /// Projects kept in `file` (created on the first `add`).
    #[must_use]
    pub fn new(file: impl Into<PathBuf>) -> Self {
        Self {
            file: file.into(),
            lock: Mutex::new(()),
        }
    }

    fn read(&self) -> seshat_core_types::Result<Vec<Project>> {
        match std::fs::read_to_string(&self.file) {
            Ok(text) => serde_json::from_str::<Vec<Project>>(&text)
                // A list written before the prefix was taken off reads like a new one.
                .map(|projects| {
                    projects
                        .into_iter()
                        .map(|project| Project {
                            path: plain_path(project.path),
                            ..project
                        })
                        .collect()
                })
                .map_err(|e| storage(format!("`{}` is not a list of projects", self.file.display()), e)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(storage(format!("`{}` could not be read", self.file.display()), e)),
        }
    }

    fn write(&self, projects: &[Project]) -> seshat_core_types::Result<()> {
        let text = serde_json::to_vec_pretty(projects).map_err(|e| storage("the projects could not be encoded", e))?;
        write_atomic(&self.file, &text)
    }
}

/// `path` without the `\\?\` prefix Windows gives a canonical path (`\\?\UNC\server\share` becomes `\\server\share`):
/// the form the person knows, which a page shows and joins file names to. Other paths are left as they are.
pub(crate) fn plain_path(path: PathBuf) -> PathBuf {
    let Some(text) = path.to_str() else {
        return path;
    };
    if let Some(unc) = text.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{unc}"));
    }
    match text.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => PathBuf::from(rest),
        _ => path,
    }
}

impl Projects for LocalProjects {
    fn list(&self) -> seshat_core_types::Result<Vec<Project>> {
        let _guard = self.lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        self.read()
    }

    fn add(&self, name: &str, path: &Path) -> seshat_core_types::Result<Project> {
        if !path.is_dir() {
            return Err(invalid(format!("`{}` is not a folder", path.display())));
        }
        let path = plain_path(path.canonicalize().unwrap_or_else(|_| path.to_path_buf()));
        let _guard = self.lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut projects = self.read()?;
        if let Some(existing) = projects.iter().find(|p| p.path == path) {
            return Ok(existing.clone());
        }
        let name = name.trim();
        let name = if name.is_empty() {
            path.file_name().and_then(|n| n.to_str()).unwrap_or("project")
        } else {
            name
        };
        let project = Project {
            id: new_id("project"),
            name: name.to_owned(),
            path,
            description: String::new(),
            tags: Vec::new(),
            color: None,
            pinned: false,
            archived: false,
            checks: None,
        };
        projects.push(project.clone());
        self.write(&projects)?;
        Ok(project)
    }

    fn update(&self, id: &str, change: ProjectChange) -> seshat_core_types::Result<Option<Project>> {
        let _guard = self.lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut projects = self.read()?;
        let Some(project) = projects.iter_mut().find(|p| p.id == id) else {
            return Ok(None);
        };
        change.apply(project)?;
        let changed = project.clone();
        self.write(&projects)?;
        Ok(Some(changed))
    }

    fn remove(&self, id: &str) -> seshat_core_types::Result<bool> {
        let _guard = self.lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut projects = self.read()?;
        let before = projects.len();
        projects.retain(|p| p.id != id);
        if projects.len() == before {
            return Ok(false);
        }
        self.write(&projects)?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::{LocalProjects, Projects as _, plain_path};
    use std::path::PathBuf;

    #[test]
    fn a_canonical_windows_path_loses_its_verbatim_prefix_and_others_stay() {
        let plain = |text: &str| plain_path(PathBuf::from(text));
        assert_eq!(plain(r"\\?\C:\work\repo"), PathBuf::from(r"C:\work\repo"));
        assert_eq!(
            plain(r"\\?\UNC\server\share\repo"),
            PathBuf::from(r"\\server\share\repo")
        );
        for kept in [r"\\?\Volume{1234}\repo", r"C:\work", "/home/me/repo", r"\\server\share"] {
            assert_eq!(plain(kept), PathBuf::from(kept), "{kept}");
        }
    }

    #[test]
    fn a_project_is_kept_and_read_back_without_the_prefix() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("projects.json");
        let projects = LocalProjects::new(&file);
        let added = projects.add("", dir.path()).unwrap();
        assert!(
            !added.path.to_string_lossy().starts_with(r"\\?\"),
            "{}",
            added.path.display()
        );
        // A list written with the prefix (before it was taken off) reads the same.
        let canonical = dir.path().canonicalize().unwrap();
        let old = serde_json::json!([{"id": "project-old", "name": "old", "path": canonical}]);
        std::fs::write(&file, old.to_string()).unwrap();
        let listed = projects.list().unwrap();
        assert_eq!(listed[0].path, plain_path(canonical));
        assert_eq!(
            projects.add("again", dir.path()).unwrap().id,
            "project-old",
            "the same folder, the same project"
        );
    }
}

#[cfg(test)]
mod project_tests {
    use super::{LocalProjects, ProjectChange, Projects as _};

    #[test]
    fn a_record_written_before_the_details_reads_with_their_defaults_and_writes_none_left_empty() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("projects.json");
        let old = serde_json::json!([{"id": "project-1", "name": "old", "path": dir.path()}]);
        std::fs::write(&file, old.to_string()).unwrap();
        let projects = LocalProjects::new(&file);
        let read = &projects.list().unwrap()[0];
        assert!(read.description.is_empty() && read.tags.is_empty() && read.color.is_none());
        assert!(!read.pinned && !read.archived);

        let pin = ProjectChange {
            pinned: Some(true),
            ..ProjectChange::default()
        };
        projects.update("project-1", pin).unwrap();
        let written = std::fs::read_to_string(&file).unwrap();
        assert!(written.contains("\"pinned\": true"), "{written}");
        assert!(
            !written.contains("description") && !written.contains("archived"),
            "{written}"
        );
    }

    #[test]
    fn a_change_is_kept_field_by_field_and_a_bad_one_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let projects = LocalProjects::new(dir.path().join("projects.json"));
        let id = projects.add("", dir.path()).unwrap().id;

        let change = ProjectChange {
            name: Some("  Demo App ".into()),
            description: Some(" Greets people. ".into()),
            tags: Some(vec![" demo ".into(), String::new(), "Demo".into(), "typescript".into()]),
            color: Some("green".into()),
            archived: Some(true),
            ..ProjectChange::default()
        };
        let changed = projects.update(&id, change).unwrap().unwrap();
        assert_eq!(
            (
                changed.name.as_str(),
                changed.description.as_str(),
                changed.tags.clone(),
                changed.color.as_deref(),
                changed.pinned,
                changed.archived
            ),
            (
                "Demo App",
                "Greets people.",
                vec!["demo".to_owned(), "typescript".to_owned()],
                Some("green"),
                false,
                true
            )
        );

        // Only what is given changes; an empty colour goes back to none.
        let colour = ProjectChange {
            color: Some(String::new()),
            ..ProjectChange::default()
        };
        let changed = projects.update(&id, colour).unwrap().unwrap();
        assert_eq!((changed.color, changed.name.as_str()), (None, "Demo App"));

        for bad in [
            ProjectChange {
                name: Some("  ".into()),
                ..ProjectChange::default()
            },
            ProjectChange {
                color: Some("pink".into()),
                ..ProjectChange::default()
            },
            ProjectChange {
                tags: Some(vec!["x".repeat(41)]),
                ..ProjectChange::default()
            },
            ProjectChange {
                tags: Some((0..21).map(|n| format!("t{n}")).collect()),
                ..ProjectChange::default()
            },
        ] {
            let mut with_pin = bad.clone();
            with_pin.pinned = Some(true);
            assert!(projects.update(&id, with_pin).is_err(), "{bad:?}");
        }
        let kept = projects.get(&id).unwrap().unwrap();
        assert!(
            !kept.pinned && kept.name == "Demo App",
            "a refused change leaves the project as it was"
        );
        assert!(
            projects
                .update("project-none", ProjectChange::default())
                .unwrap()
                .is_none()
        );
    }
}
