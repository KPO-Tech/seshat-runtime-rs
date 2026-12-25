//! Skill repositories installed in one click (14.10d2): a repository of skills downloaded at a commit, kept in
//! `<data>/skill-repos/<name>`, its skills offered to the agent like the host's own.
//!
//! Written from what `SeshatOS`'s backend did (no code copied). The download goes on as a task: `git` when there is one
//! (a shallow clone, or the one commit the catalog names), else GitHub's zip of that commit, bounded and without links;
//! into a staging folder moved in place only when whole, so a cut download never leaves half a repository among the
//! others. Beside it, `.seshat-install.json` says which of its skills were chosen, and whether the installation waits
//! for the person (its environment, 14.10d3). The list of repositories the app offers is the app's (a product choice):
//! it gives it with [`Host::with_skill_catalog`].

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use seshat_agent_skills::SkillSet;
use seshat_core_egress::{EgressClient, EgressPolicy};
use tokio::io::AsyncReadExt as _;

use crate::extensions::skill_env::{CommandNeed, SkillInstallPlan, Spec};
use crate::host::Host;
use crate::store::tasks::{TaskInfo, TaskReporter};
use crate::util::invalid;

/// The file beside a repository that says how it was installed.
pub const INSTALL_FILE: &str = ".seshat-install.json";
/// The file at the root of a repository downloaded as an archive: it stands for the `.git` a clone has (the repository
/// is whole) and says where it came from.
const DOWNLOAD_MARKER: &str = ".seshat-model-download";
/// The hosts a repository may come from, over HTTPS.
const HOSTS: [&str; 2] = ["github.com", "gitlab.com"];
/// How long a download may take: a large repository on a slow line still has half an hour.
const DOWNLOAD_LIMIT: Duration = Duration::from_mins(30);
/// What an archive may hold: these keep a hostile or broken one from filling the disk.
const ARCHIVE_BYTES: u64 = 300 * 1024 * 1024;
/// How many times git is tried before the archive is (a cut connection leaves nothing to resume).
const GIT_ATTEMPTS: u32 = 3;
const UNPACKED_BYTES: u64 = 1024 * 1024 * 1024;
const ARCHIVE_FILES: usize = 50_000;
/// Hidden folders where repositories keep skills for other tools, read as well (the loader skips hidden folders).
const HIDDEN_SKILL_FOLDERS: [&str; 2] = [".claude/skills", ".agents/skills"];

/// A repository the app offers to install.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct SkillRepoEntry {
    /// The folder it is kept in: two repositories that end in the same word never share one.
    pub name: String,
    /// Its address (HTTPS, GitHub or GitLab).
    pub url: String,
    /// The commit it is installed at: a repository that moves under the person is a way in.
    pub commit: Option<String>,
    /// What it is for.
    pub description: String,
    /// Its kind of use (`Presentations`, `Security`).
    pub category: Option<String>,
    /// The skills chosen from it, by folder name; all of them when empty.
    pub skills: Vec<String>,
    /// What its skills use besides the agent (`Python 3.10+`, `Docker`).
    pub needs: Vec<String>,
    /// The oldest Python its skills accept (`3.10` when none).
    pub python_minimum: Option<String>,
    /// Python packages its skills use and its files do not list.
    pub python_packages: Vec<String>,
    /// A Python environment of its own even with no package: its scripts must run with a Python the app controls.
    pub python_required: bool,
    /// Programs its skills run that no environment holds (LaTeX): looked for, named in the plan when missing.
    pub commands: Vec<CommandNeed>,
}

impl SkillRepoEntry {
    /// An entry: its folder name, its address, what it is for.
    #[must_use]
    pub fn new(name: impl Into<String>, url: impl Into<String>, description: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            url: url.into(),
            commit: None,
            description: description.into(),
            category: None,
            skills: Vec::new(),
            needs: Vec::new(),
            python_minimum: None,
            python_packages: Vec::new(),
            python_required: false,
            commands: Vec::new(),
        }
    }

    /// The oldest Python its skills accept.
    #[must_use]
    pub fn python(mut self, minimum: impl Into<String>) -> Self {
        self.python_minimum = Some(minimum.into());
        self
    }

    /// Python packages its skills use and its files do not list.
    #[must_use]
    pub fn python_packages<S: Into<String>>(mut self, packages: impl IntoIterator<Item = S>) -> Self {
        self.python_packages = packages.into_iter().map(Into::into).collect();
        self
    }

    /// A Python environment of its own even with no package.
    #[must_use]
    pub fn python_required(mut self) -> Self {
        self.python_required = true;
        self
    }

    /// A program its skills run that no environment holds.
    #[must_use]
    pub fn command(mut self, need: CommandNeed) -> Self {
        self.commands.push(need);
        self
    }

    fn spec(&self) -> Spec {
        Spec {
            include: self.skills.clone(),
            python_minimum: self.python_minimum.clone(),
            python_packages: self.python_packages.clone(),
            python_required: self.python_required,
            commands: self.commands.clone(),
        }
    }

    /// Installed at `commit` (40 hexadecimal digits).
    #[must_use]
    pub fn at(mut self, commit: impl Into<String>) -> Self {
        self.commit = Some(commit.into());
        self
    }

    /// Its kind of use.
    #[must_use]
    pub fn category(mut self, category: impl Into<String>) -> Self {
        self.category = Some(category.into());
        self
    }

    /// The skills chosen from it.
    #[must_use]
    pub fn skills<S: Into<String>>(mut self, skills: impl IntoIterator<Item = S>) -> Self {
        self.skills = skills.into_iter().map(Into::into).collect();
        self
    }

    /// What its skills use besides the agent.
    #[must_use]
    pub fn needs<S: Into<String>>(mut self, needs: impl IntoIterator<Item = S>) -> Self {
        self.needs = needs.into_iter().map(Into::into).collect();
        self
    }
}

/// How a repository was installed (its `.seshat-install.json`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct RepoInstall {
    /// The skills chosen, by folder name; all of them when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) include: Vec<String>,
    /// The installation is not finished (its environment waits for the person): its skills are not offered.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) pending: bool,
    /// The interpreter of the Python environment made for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) python: Option<PathBuf>,
    /// The folder of the Node packages installed for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) node_modules: Option<PathBuf>,
}

fn write_install(repo: &Path, install: &RepoInstall) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(install).map_err(|e| e.to_string())?;
    std::fs::write(repo.join(INSTALL_FILE), bytes).map_err(|e| format!("the installation could not be recorded: {e}"))
}

/// The note a repository's skills start with: the environment made for it, when there is one.
pub(crate) fn environment_note(repo: &Path) -> Option<String> {
    let install = read_install(repo)?;
    crate::extensions::skill_env::environment_note(install.python.as_deref(), install.node_modules.as_deref())
}

pub(crate) fn read_install(repo: &Path) -> Option<RepoInstall> {
    serde_json::from_slice(&std::fs::read(repo.join(INSTALL_FILE)).ok()?).ok()
}

/// A repository installed here.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct InstalledRepo {
    /// Its folder name.
    pub name: String,
    /// Where it came from, when known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// How many of its skills are offered.
    pub skill_count: usize,
}

/// A repository the app offers, and whether it is installed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct CatalogItem {
    /// Its folder name.
    pub name: String,
    /// Its address.
    pub url: String,
    /// What it is for.
    pub description: String,
    /// Whether it is installed.
    pub installed: bool,
    /// Its kind of use.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    /// How many skills it brings.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skill_count: Option<usize>,
    /// What its skills use besides the agent.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub needs: Vec<String>,
}

/// The folders a repository's skills are read from: the repository, and the hidden folders other tools use.
pub(crate) fn skill_roots(repo: &Path) -> Vec<PathBuf> {
    std::iter::once(repo.to_path_buf())
        .chain(
            HIDDEN_SKILL_FOLDERS
                .iter()
                .map(|folder| repo.join(folder))
                .filter(|folder| folder.is_dir()),
        )
        .collect()
}

/// The skills a repository offers: those chosen (by folder name), none while it is pending.
pub(crate) fn offered(repo: &Path) -> SkillSet {
    let install = read_install(repo).unwrap_or_default();
    let (set, _problems) = SkillSet::discover(&skill_roots(repo));
    if install.pending {
        let names: Vec<String> = set.iter().map(|skill| skill.name.clone()).collect();
        return set.without(names);
    }
    if install.include.is_empty() {
        return set;
    }
    let unchosen: Vec<String> = set
        .iter()
        .filter(|skill| {
            let folder = skill
                .dir
                .file_name()
                .map(|name| name.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            !install.include.iter().any(|wanted| wanted.to_lowercase() == folder)
        })
        .map(|skill| skill.name.clone())
        .collect();
    set.without(unchosen)
}

/// Whether `dir` holds a whole repository: a clone, or an archive downloaded without git.
fn is_downloaded(dir: &Path) -> bool {
    dir.join(".git").exists() || dir.join(DOWNLOAD_MARKER).is_file()
}

/// A name that can be a folder of its own: never empty, `.` or `..`, nor holding a separator.
fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && name.len() <= 100
        && name.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

/// The address without what does not change the repository: a trailing `/`, `.git`, the case.
fn same_repo(a: &str, b: &str) -> bool {
    let clean = |url: &str| url.trim().trim_end_matches('/').trim_end_matches(".git").to_lowercase();
    clean(a) == clean(b)
}

/// The owner and the repository of an address on an allowed host, over HTTPS.
fn parse(url: &str) -> Result<(String, String, String), String> {
    let parsed = reqwest::Url::parse(url.trim()).map_err(|_| format!("`{url}` is not an address"))?;
    if parsed.scheme() != "https" {
        return Err("a repository is downloaded over HTTPS only".to_owned());
    }
    let host = parsed
        .host_str()
        .unwrap_or_default()
        .trim_start_matches("www.")
        .to_lowercase();
    if !HOSTS.contains(&host.as_str()) {
        return Err(format!("repositories come from {} only", HOSTS.join(" or ")));
    }
    let parts: Vec<&str> = parsed
        .path()
        .trim_matches('/')
        .split('/')
        .filter(|p| !p.is_empty())
        .collect();
    let [owner, repo] = parts.as_slice() else {
        return Err("the address does not name a repository (`https://github.com/owner/repository`)".to_owned());
    };
    Ok((host, (*owner).to_owned(), repo.trim_end_matches(".git").to_owned()))
}

/// A commit: 40 hexadecimal digits, which nobody can move.
fn is_commit(reference: &str) -> bool {
    reference.len() == 40 && reference.chars().all(|c| c.is_ascii_hexdigit())
}

/// The skill repositories of a host.
#[derive(Clone, Copy)]
pub struct SkillRepos<'a> {
    host: &'a Host,
}

impl std::fmt::Debug for SkillRepos<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SkillRepos").finish_non_exhaustive()
    }
}

impl Host {
    /// The skill repositories: installed, offered, installing, removing.
    #[must_use]
    pub fn skill_repos(&self) -> SkillRepos<'_> {
        SkillRepos { host: self }
    }

    /// The repositories the app offers to install (its own choice, each at a commit).
    #[must_use]
    pub fn with_skill_catalog(mut self, entries: Vec<SkillRepoEntry>) -> Self {
        self.skill_catalog = entries;
        self
    }
}

impl SkillRepos<'_> {
    /// Where the repositories are kept.
    #[must_use]
    pub fn dir(&self) -> PathBuf {
        self.host.data_dir().join("skill-repos")
    }

    fn environment_dir(self, name: &str) -> PathBuf {
        self.host.data_dir().join("skill-envs").join(name)
    }

    /// What an installed repository asks of the app's list, or what its install file chose when the app offers it not.
    fn spec_of(self, name: &str) -> Spec {
        match self.host.skill_catalog.iter().find(|entry| entry.name == name) {
            Some(entry) => entry.spec(),
            None => Spec {
                include: read_install(&self.dir().join(name)).unwrap_or_default().include,
                ..Spec::default()
            },
        }
    }

    /// What the skills of a downloaded repository need: how many skills it brings, the plan, and whether the person
    /// has to agree to it before the skills can be used.
    ///
    /// # Errors
    /// There is no such repository.
    pub async fn plan(self, name: &str) -> seshat_core_types::Result<(usize, SkillInstallPlan, bool)> {
        let repo = self.dir().join(name);
        if !valid_name(name) || !is_downloaded(&repo) {
            return Err(invalid(format!("there is no repository `{name}`")));
        }
        let spec = self.spec_of(name);
        let plan = crate::extensions::skill_env::detect(&repo, &spec).await;
        let waits = read_install(&repo).is_some_and(|install| install.pending);
        let (all, _) = SkillSet::discover(&skill_roots(&repo));
        let count = all
            .iter()
            .filter(|skill| {
                let folder = skill
                    .dir
                    .file_name()
                    .map(|n| n.to_string_lossy().to_lowercase())
                    .unwrap_or_default();
                spec.include.is_empty() || spec.include.iter().any(|wanted| wanted.to_lowercase() == folder)
            })
            .count();
        Ok((count, plan, waits))
    }

    /// Makes the environment of a downloaded repository the person agreed to, as a task (`skill.environment`); when it
    /// is made, the repository's skills are offered.
    ///
    /// # Errors
    /// There is no such repository.
    pub fn prepare_environment(self, name: &str) -> seshat_core_types::Result<TaskInfo> {
        let repo = self.dir().join(name);
        if !valid_name(name) || !is_downloaded(&repo) {
            return Err(invalid(format!("there is no repository `{name}`")));
        }
        let spec = self.spec_of(name);
        let env_dir = self.environment_dir(name);
        let (task, _) = self.host.background_tasks().start(
            "skill.environment",
            name,
            &format!("Preparing {name}"),
            Box::new(move |report| {
                Box::pin(async move {
                    let made = crate::extensions::skill_env::make(&repo, &env_dir, &spec, &report).await?;
                    let install = RepoInstall {
                        include: spec.include.clone(),
                        pending: false,
                        python: made.python,
                        node_modules: made.node_modules,
                    };
                    write_install(&repo, &install)
                })
            }),
        );
        Ok(task)
    }

    fn staging(self, name: &str) -> PathBuf {
        self.host.data_dir().join("cache").join("skill-staging").join(name)
    }

    /// The repositories installed, by name.
    #[must_use]
    pub fn installed(&self) -> Vec<InstalledRepo> {
        let Ok(entries) = std::fs::read_dir(self.dir()) else {
            return Vec::new();
        };
        let mut repos: Vec<InstalledRepo> = entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| is_downloaded(path))
            .map(|path| InstalledRepo {
                name: path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                url: std::fs::read_to_string(path.join(DOWNLOAD_MARKER))
                    .ok()
                    .map(|text| text.trim().to_owned())
                    .or_else(|| git_remote(&path)),
                skill_count: offered(&path).len(),
            })
            .collect();
        repos.sort_by(|a, b| a.name.cmp(&b.name));
        repos
    }

    /// The repositories the app offers, and whether each is installed.
    #[must_use]
    pub fn catalog(&self) -> Vec<CatalogItem> {
        let installed: Vec<String> = self.installed().into_iter().map(|repo| repo.name).collect();
        self.host
            .skill_catalog
            .iter()
            .map(|entry| CatalogItem {
                name: entry.name.clone(),
                url: entry.url.clone(),
                description: entry.description.clone(),
                installed: installed.contains(&entry.name),
                category: entry.category.clone(),
                skill_count: (!entry.skills.is_empty()).then_some(entry.skills.len()),
                needs: entry.needs.clone(),
            })
            .collect()
    }

    /// Starts downloading the repository at `url`, as a task (`skill.clone`): at the catalog's commit with its chosen
    /// skills when the app offers it, else as it is today with all its skills. A download of it already running is
    /// returned instead of a second.
    ///
    /// # Errors
    /// The address is not an HTTPS one of GitHub or GitLab, does not name a repository, or the repository is already
    /// installed.
    pub fn install(&self, url: &str) -> seshat_core_types::Result<(String, TaskInfo)> {
        let (host, owner, repo) = parse(url).map_err(invalid)?;
        let entry = self
            .host
            .skill_catalog
            .iter()
            .find(|entry| same_repo(&entry.url, url))
            .cloned();
        let name = entry.as_ref().map_or(repo.clone(), |entry| entry.name.clone());
        if !valid_name(&name) {
            return Err(invalid("the address does not name a repository"));
        }
        let target = self.dir().join(&name);
        let pending = read_install(&target).is_some_and(|install| install.pending);
        if is_downloaded(&target) && !pending {
            return Err(invalid(format!("the repository `{name}` is already installed")));
        }
        let job = Download {
            url: format!("https://{host}/{owner}/{repo}"),
            github: (host == "github.com").then(|| (owner.clone(), repo.clone())),
            commit: entry
                .as_ref()
                .and_then(|entry| entry.commit.clone())
                .filter(|c| is_commit(c)),
            spec: entry.map(|entry| entry.spec()).unwrap_or_default(),
            staging: self.staging(&name),
            target,
            egress: self.host.egress(),
        };
        let (task, _) = self.host.background_tasks().start(
            "skill.clone",
            &name,
            &format!("Downloading {name}"),
            Box::new(move |report| Box::pin(job.run(report))),
        );
        Ok((name, task))
    }

    /// Removes an installed repository; `false` when there is none.
    ///
    /// # Errors
    /// The name is not a repository's, or its folder cannot be removed.
    pub fn remove(&self, name: &str) -> seshat_core_types::Result<bool> {
        if !valid_name(name) {
            return Err(invalid(format!("`{name}` is not a repository's name")));
        }
        let target = self.dir().join(name);
        let _ = remove_tree(&self.environment_dir(name));
        if !target.exists() {
            return Ok(false);
        }
        remove_tree(&target).map_err(|e| invalid(format!("`{name}` could not be removed: {e}")))?;
        Ok(true)
    }
}

/// Removes a folder, read-only files too (git keeps its objects read-only on Windows).
fn remove_tree(dir: &Path) -> std::io::Result<()> {
    match std::fs::remove_dir_all(dir) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => {
            for entry in walk(dir) {
                let Ok(meta) = std::fs::metadata(&entry) else { continue };
                let mut permissions = meta.permissions();
                if permissions.readonly() {
                    #[allow(clippy::permissions_set_readonly_false)] // To delete it, not to share it.
                    permissions.set_readonly(false);
                    let _ = std::fs::set_permissions(&entry, permissions);
                }
            }
            std::fs::remove_dir_all(dir)
        }
    }
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(next) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&next) else {
            continue;
        };
        for entry in entries.filter_map(Result::ok) {
            let path = entry.path();
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                stack.push(path.clone());
            }
            found.push(path);
        }
    }
    found
}

/// The `origin` of a clone, read from its configuration (never by running git in a cloned folder).
fn git_remote(repo: &Path) -> Option<String> {
    let config = std::fs::read_to_string(repo.join(".git").join("config")).ok()?;
    let mut in_origin = false;
    for line in config.lines().map(str::trim) {
        if line.starts_with('[') {
            in_origin = line == "[remote \"origin\"]";
        } else if in_origin && let Some(url) = line.strip_prefix("url") {
            return Some(url.trim_start_matches([' ', '=']).trim().to_owned());
        }
    }
    None
}

/// One download, owned by its task.
struct Download {
    url: String,
    /// The owner and repository on GitHub, for the archive when there is no git.
    github: Option<(String, String)>,
    commit: Option<String>,
    spec: Spec,
    staging: PathBuf,
    target: PathBuf,
    egress: Arc<EgressPolicy>,
}

impl Download {
    async fn run(self, report: TaskReporter) -> Result<(), String> {
        report.step(1, 2, "Downloading the skills");
        let _ = remove_tree(&self.staging);
        if let Some(parent) = self.staging.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let downloaded = tokio::select! {
            () = report.cancelled().cancelled() => Err("cancelled".to_owned()),
            ended = tokio::time::timeout(DOWNLOAD_LIMIT, self.download(&report)) => {
                ended.unwrap_or_else(|_| Err("the download took too long".to_owned()))
            }
        };
        if let Err(error) = downloaded {
            let _ = remove_tree(&self.staging);
            return Err(error);
        }
        report.step(2, 2, "Reading the skills");
        // A repository left pending (its environment not made) is replaced by this download.
        let _ = remove_tree(&self.target);
        if let Some(parent) = self.target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::rename(&self.staging, &self.target)
            .map_err(|e| format!("the repository could not be put in place: {e}"))?;
        // What its skills need is read now: when something has to be installed, its skills wait for the person.
        let plan = crate::extensions::skill_env::detect(&self.target, &self.spec).await;
        if !self.spec.include.is_empty() || !plan.is_empty() {
            let install = RepoInstall {
                include: self.spec.include.clone(),
                pending: !plan.is_empty(),
                ..RepoInstall::default()
            };
            if let Err(error) = write_install(&self.target, &install) {
                let _ = remove_tree(&self.target);
                return Err(error);
            }
        }
        report.detail(&format!("{} skills", offered(&self.target).len()));
        Ok(())
    }

    async fn download(&self, report: &TaskReporter) -> Result<(), String> {
        if git_available().await {
            // A slow or cut line (a server closing the connection half way: "early EOF") ends a git download with nothing kept, and git
            // cannot resume: the download is made again from nothing, then tried as GitHub's archive before the task fails.
            let mut last = String::new();
            for attempt in 1..=GIT_ATTEMPTS {
                if attempt > 1 {
                    report.detail(&format!(
                        "The connection dropped, trying again ({attempt} of {GIT_ATTEMPTS})"
                    ));
                    let _ = remove_tree(&self.staging);
                }
                match self.clone_with_git(report).await {
                    Ok(()) => return Ok(()),
                    Err(error) => last = error,
                }
            }
            let _ = remove_tree(&self.staging);
            let Some((owner, repo)) = &self.github else {
                return Err(last);
            };
            report.detail("git kept failing, downloading the archive instead");
            return self
                .download_archive(owner, repo, report)
                .await
                .map_err(|error| format!("{last}; then the archive: {error}"));
        }
        let Some((owner, repo)) = &self.github else {
            return Err("git is needed to download a repository that is not on GitHub".to_owned());
        };
        self.download_archive(owner, repo, report).await
    }

    async fn clone_with_git(&self, report: &TaskReporter) -> Result<(), String> {
        let staging = self.staging.display().to_string();
        match &self.commit {
            // git clone cannot take a commit: the repository is made empty, the commit fetched by its number.
            Some(commit) => {
                run_git(&["init", "--quiet", &staging], None, report).await?;
                run_git(&["remote", "add", "origin", &self.url], Some(&self.staging), report).await?;
                run_git(
                    &["fetch", "--depth", "1", "--progress", "origin", commit],
                    Some(&self.staging),
                    report,
                )
                .await?;
                run_git(&["checkout", "--quiet", "FETCH_HEAD"], Some(&self.staging), report).await
            }
            None => {
                run_git(
                    &["clone", "--depth", "1", "--progress", &self.url, &staging],
                    None,
                    report,
                )
                .await
            }
        }
    }

    async fn download_archive(&self, owner: &str, repo: &str, report: &TaskReporter) -> Result<(), String> {
        let reference = self.commit.as_deref().unwrap_or("HEAD");
        let address = format!("https://codeload.github.com/{owner}/{repo}/zip/{reference}");
        report.detail("Downloading the archive (git is not installed)");
        let client = EgressClient::new(Arc::clone(&self.egress), Duration::from_secs(30)).map_err(|e| e.to_string())?;
        let mut response = client
            .get(&address)
            .send()
            .await
            .map_err(|e| format!("the download failed: {e}"))?;
        if !response.status().is_success() {
            return Err(format!("the download failed: {}", response.status()));
        }
        let archive = self.staging.with_extension("zip");
        let mut file = std::fs::File::create(&archive).map_err(|e| e.to_string())?;
        let mut received: u64 = 0;
        let mut told = 0;
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|e| format!("the download failed: {e}"))?
        {
            received += chunk.len() as u64;
            if received > ARCHIVE_BYTES {
                let _ = std::fs::remove_file(&archive);
                return Err("the archive is too large".to_owned());
            }
            std::io::Write::write_all(&mut file, &chunk).map_err(|e| e.to_string())?;
            if received / (1024 * 1024) > told {
                told = received / (1024 * 1024);
                report.detail(&format!("Received {told} MB"));
            }
        }
        drop(file);
        let staging = self.staging.clone();
        let url = self.url.clone();
        tokio::task::spawn_blocking(move || {
            unpack(&archive, &staging, &url).inspect(|()| {
                let _ = std::fs::remove_file(&archive);
            })
        })
        .await
        .map_err(|e| e.to_string())?
    }
}

/// Writes the files of a GitHub zip into `dest` (which must not exist), without the folder named after the repository
/// and the commit that wraps them; links are left out (on Windows they need a privilege, and a link could lead out).
fn unpack(archive: &Path, dest: &Path, url: &str) -> Result<(), String> {
    let file = std::fs::File::open(archive).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| format!("the archive is not a zip: {e}"))?;
    if zip.len() > ARCHIVE_FILES {
        return Err("the archive holds too many files".to_owned());
    }
    std::fs::create_dir_all(dest).map_err(|e| e.to_string())?;
    let mut written: u64 = 0;
    for index in 0..zip.len() {
        let mut entry = zip.by_index(index).map_err(|e| e.to_string())?;
        let Some(inside) = entry.enclosed_name() else { continue };
        // The first component is the wrapping folder.
        let relative: PathBuf = inside.components().skip(1).collect();
        if relative.as_os_str().is_empty() || entry.is_symlink() {
            continue;
        }
        let path = dest.join(&relative);
        if entry.is_dir() {
            std::fs::create_dir_all(&path).map_err(|e| e.to_string())?;
            continue;
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mut bytes = Vec::new();
        (&mut entry)
            .take(UNPACKED_BYTES - written + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        written += bytes.len() as u64;
        if written > UNPACKED_BYTES {
            return Err("the archive unpacks to too much".to_owned());
        }
        std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
    }
    std::fs::write(dest.join(DOWNLOAD_MARKER), url).map_err(|e| e.to_string())
}

async fn git_available() -> bool {
    let mut command = tokio::process::Command::new("git");
    command
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    no_window(&mut command);
    command.status().await.is_ok_and(|status| status.success())
}

fn no_window(command: &mut tokio::process::Command) {
    // No console window flashing up on Windows.
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    #[cfg(not(windows))]
    let _ = command;
}

/// Runs git, its progress ("Receiving objects: 45%") passed on as it prints it, and says what went wrong in its words.
async fn run_git(args: &[&str], dir: Option<&Path>, report: &TaskReporter) -> Result<(), String> {
    let mut command = tokio::process::Command::new("git");
    command
        // Never a prompt for a password, never a program named by a repository's configuration.
        .args(["-c", "core.fsmonitor=false", "-c", "credential.helper="])
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if let Some(dir) = dir {
        command.current_dir(dir);
    }
    no_window(&mut command);
    let mut child = command.spawn().map_err(|e| format!("git could not start: {e}"))?;
    let mut stderr = child.stderr.take().ok_or("git's output could not be read")?;
    let mut said = String::new();
    let mut buffer = [0_u8; 4096];
    loop {
        let read = stderr.read(&mut buffer).await.map_err(|e| e.to_string())?;
        if read == 0 {
            break;
        }
        let text = String::from_utf8_lossy(&buffer[..read]);
        for line in text.split(['\r', '\n']).map(str::trim).filter(|line| !line.is_empty()) {
            report.detail(line);
            said = line.to_owned();
            report.log(line);
        }
    }
    let status = child.wait().await.map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(if said.is_empty() { "git failed".to_owned() } else { said })
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use super::{DOWNLOAD_MARKER, is_commit, parse, same_repo, unpack, valid_name};

    #[test]
    fn an_address_is_https_on_github_or_gitlab_and_names_one_repository() {
        assert_eq!(
            parse("https://github.com/obra/superpowers.git").unwrap(),
            ("github.com".to_owned(), "obra".to_owned(), "superpowers".to_owned())
        );
        assert!(parse("https://www.gitlab.com/group/project").is_ok());
        for refused in [
            "http://github.com/obra/superpowers",
            "https://example.com/obra/superpowers",
            "https://github.com/obra",
            "https://github.com/obra/superpowers/tree/main",
            "not an address",
        ] {
            assert!(parse(refused).is_err(), "{refused}");
        }
    }

    #[test]
    fn names_commits_and_the_same_repository() {
        assert!(valid_name("scientific-agent-skills") && valid_name("a.b_c"));
        assert!(!valid_name("..") && !valid_name("a/b") && !valid_name(""));
        assert!(is_commit("22f0b463e7a5e579904dd6211a520321035526f7") && !is_commit("main"));
        assert!(same_repo(
            "https://github.com/Obra/Superpowers.git/",
            "https://github.com/obra/superpowers"
        ));
    }

    #[test]
    fn a_github_archive_is_unpacked_without_its_wrapping_folder_nor_a_path_out_of_it() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("repo.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&archive).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        zip.add_directory("superpowers-22f0b46/", options).unwrap();
        zip.start_file("superpowers-22f0b46/skills/brainstorming/SKILL.md", options)
            .unwrap();
        zip.write_all(b"---\nname: brainstorming\n---\n").unwrap();
        zip.start_file("superpowers-22f0b46/../../escape.txt", options).unwrap();
        zip.write_all(b"out").unwrap();
        zip.finish().unwrap();

        let dest = dir.path().join("superpowers");
        unpack(&archive, &dest, "https://github.com/obra/superpowers").unwrap();
        assert!(dest.join("skills/brainstorming/SKILL.md").is_file());
        assert!(!dir.path().join("escape.txt").exists() && !dest.join("escape.txt").exists());
        assert_eq!(
            std::fs::read_to_string(dest.join(DOWNLOAD_MARKER)).unwrap(),
            "https://github.com/obra/superpowers",
            "the marker says the repository is whole, and where it came from"
        );
    }
}
