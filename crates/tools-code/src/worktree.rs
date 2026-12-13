//! `enter_worktree` and `exit_worktree` (feature `git`): work on a branch of its own, in a copy of the project (a git worktree) that
//! leaves the main checkout as it is. After `enter_worktree` every call of the run works in the copy (the run's [`WorkDir`] is moved);
//! `exit_worktree` goes back, keeping the copy or removing it.
//!
//! The copies live in `.seshat/worktrees/<name>` of the repository, which is kept out of git's sight through `.git/info/exclude`
//! (nothing tracked changes). A host that wants the worktree to outlive a turn keeps what [`Worktrees::active`] says and gives it back
//! with [`Worktrees::restore`].

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::git::{Git, revision, to_args};
use seshat_agent_tools::{Tool, ToolContext, ToolOutput, Typed, TypedTool, WorkDir};

/// The names of the worktree tools, for a host that defers them behind `tool_search`.
pub const WORKTREE_TOOLS: &[&str] = &["enter_worktree", "exit_worktree"];

const LIMIT: usize = 256 * 1024;

/// The worktree a run is in.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ActiveWorktree {
    /// Where the copy is.
    pub path: PathBuf,
    /// Its branch.
    pub branch: String,
    /// The directory the run was in before (the main checkout, or where it started).
    pub original: PathBuf,
}

type OnChange = Arc<dyn Fn(Option<&ActiveWorktree>) + Send + Sync>;

/// The worktree of a session: what the two tools share.
#[derive(Clone)]
pub struct Worktrees {
    git: Git,
    active: Arc<Mutex<Option<ActiveWorktree>>>,
    on_change: Option<OnChange>,
}

impl std::fmt::Debug for Worktrees {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Worktrees")
            .field("active", &self.active())
            .finish_non_exhaustive()
    }
}

impl Default for Worktrees {
    fn default() -> Self {
        Self::new(Git::new())
    }
}

impl Worktrees {
    /// The tools, running `git` through `git`'s executor.
    #[must_use]
    pub fn new(git: Git) -> Self {
        Self {
            git,
            active: Arc::new(Mutex::new(None)),
            on_change: None,
        }
    }

    /// Calls `callback` each time the worktree is entered or left, so a host can keep it.
    #[must_use]
    pub fn on_change(mut self, callback: impl Fn(Option<&ActiveWorktree>) + Send + Sync + 'static) -> Self {
        self.on_change = Some(Arc::new(callback));
        self
    }

    /// The worktree the session is in, if any.
    #[must_use]
    pub fn active(&self) -> Option<ActiveWorktree> {
        self.active.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Puts back a worktree kept by a host (the session was already in it).
    pub fn restore(&self, active: Option<ActiveWorktree>) {
        *self.active.lock().unwrap_or_else(PoisonError::into_inner) = active;
    }

    fn set(&self, active: Option<&ActiveWorktree>) {
        self.active
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone_from(&active.cloned());
        if let Some(callback) = &self.on_change {
            callback(active);
        }
    }

    /// `enter_worktree` and `exit_worktree`.
    #[must_use]
    pub fn tools(&self) -> Vec<Arc<dyn Tool>> {
        vec![
            Arc::new(Typed::new(EnterTool(self.clone()))),
            Arc::new(Typed::new(ExitTool(self.clone()))),
        ]
    }
}

/// Arguments of `enter_worktree`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnterWorktreeArgs {
    /// A short name for the copy (letters, digits, `-`, `_`); made up when left out.
    #[serde(default)]
    pub name: Option<String>,
    /// The new branch (default `seshat/<name>`).
    #[serde(default)]
    pub branch: Option<String>,
    /// What the branch starts from (default HEAD).
    #[serde(default)]
    pub start: Option<String>,
}

struct EnterTool(Worktrees);

impl TypedTool for EnterTool {
    type Args = EnterWorktreeArgs;

    fn name(&self) -> &'static str {
        "enter_worktree"
    }

    fn description(&self) -> &'static str {
        "Work on a new git branch in a copy of the project (a git worktree) that leaves the main checkout as it is. Every file and shell call after this works in the copy, until exit_worktree. Use it for an experiment or a change the person wants kept apart."
    }

    async fn run(&self, args: EnterWorktreeArgs, ctx: &ToolContext) -> ToolOutput {
        let this = &self.0;
        if let Some(active) = this.active() {
            return ToolOutput::error(format!(
                "already in the worktree `{}` (branch `{}`): exit_worktree first",
                active.path.display(),
                active.branch
            ));
        }
        let Some(cell) = ctx.extension::<WorkDir>() else {
            return ToolOutput::error("this host cannot move the working directory, so a worktree cannot be entered");
        };
        let name = match slug(args.name.as_deref()) {
            Ok(name) => name,
            Err(message) => return ToolOutput::error(message),
        };
        let branch = match args
            .branch
            .as_deref()
            .map(str::trim)
            .filter(|branch| !branch.is_empty())
        {
            Some(branch) => match revision(branch, "branch") {
                Ok(branch) => branch,
                Err(message) => return ToolOutput::error(message),
            },
            None => format!("seshat/{name}"),
        };
        let start = match args.start.as_deref().map(str::trim).filter(|start| !start.is_empty()) {
            Some(start) => match revision(start, "start") {
                Ok(start) => Some(start),
                Err(message) => return ToolOutput::error(message),
            },
            None => None,
        };
        let root = match this
            .git
            .run(ctx, to_args(&["rev-parse", "--show-toplevel"]), LIMIT)
            .await
        {
            Ok((text, _)) => PathBuf::from(text.trim()),
            Err(_) => return ToolOutput::error("the working directory is not inside a git repository"),
        };
        let path = root.join(".seshat").join("worktrees").join(&name);
        if path.exists() {
            return ToolOutput::error(format!("`{}` already exists: pick another name", path.display()));
        }
        exclude_from_git(ctx, &this.git).await;
        let mut command: Vec<OsString> = to_args(&["worktree", "add", "-b", &branch]);
        command.push(path.clone().into_os_string());
        if let Some(start) = &start {
            command.push(start.into());
        }
        if let Err(message) = this.git.run(ctx, command, LIMIT).await {
            return ToolOutput::error(message);
        }
        let original = ctx.working_dir.clone();
        // Where the run was inside the repository is where it is inside the copy.
        let inside = original.strip_prefix(&root).map(Path::to_path_buf).unwrap_or_default();
        let target = path.join(inside);
        let target = if target.is_dir() { target } else { path.clone() };
        cell.set(&target);
        this.set(Some(&ActiveWorktree {
            path: path.clone(),
            branch: branch.clone(),
            original,
        }));
        ToolOutput::text(format!(
            "Now working in the worktree `{}` on the new branch `{branch}`. The main checkout is untouched. Call exit_worktree to go back.",
            target.display()
        ))
    }
}

/// Arguments of `exit_worktree`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExitWorktreeArgs {
    /// Delete the copy and its branch (default: keep both, for the person to look at, merge or delete).
    #[serde(default)]
    pub remove: bool,
    /// With `remove`: delete even when the copy has changes that are not committed or commits that no other branch has.
    #[serde(default)]
    pub discard: bool,
}

struct ExitTool(Worktrees);

impl TypedTool for ExitTool {
    type Args = ExitWorktreeArgs;

    fn name(&self) -> &'static str {
        "exit_worktree"
    }

    fn description(&self) -> &'static str {
        "Go back to the directory you were in before enter_worktree. The copy and its branch are kept unless `remove` is set; removing one that holds work not committed or not on another branch is refused unless `discard` is set."
    }

    async fn run(&self, args: ExitWorktreeArgs, ctx: &ToolContext) -> ToolOutput {
        let this = &self.0;
        let Some(active) = this.active() else {
            return ToolOutput::error("not in a worktree: enter_worktree first");
        };
        let Some(cell) = ctx.extension::<WorkDir>() else {
            return ToolOutput::error("this host cannot move the working directory");
        };
        let inside = ToolContext::new(&active.path, ctx.cancel.clone());
        let mut left = String::new();
        if args.remove && !args.discard {
            match this.git.run(&inside, to_args(&["status", "--porcelain"]), LIMIT).await {
                Ok((text, _)) if !text.trim().is_empty() => {
                    return ToolOutput::error(format!(
                        "the worktree has changes that are not committed:\n{}\ncommit them (git_commit), or set `discard` to throw them away",
                        text.trim()
                    ));
                }
                Ok(_) => {}
                Err(message) => return ToolOutput::error(message),
            }
            match unmerged_commits(&this.git, &inside, &active.branch).await {
                Ok(0) => {}
                Ok(count) => {
                    return ToolOutput::error(format!(
                        "the branch `{}` has {count} commit(s) that no other branch has: merge it first, or set `discard` to throw them away",
                        active.branch
                    ));
                }
                Err(message) => return ToolOutput::error(message),
            }
        }
        // Back first: nothing below runs inside the copy that is about to go.
        cell.set(&active.original);
        this.set(None);
        let outside = ToolContext::new(&active.original, ctx.cancel.clone());
        if args.remove {
            let mut command = to_args(&["worktree", "remove", "--force"]);
            command.push(active.path.clone().into_os_string());
            if let Err(message) = this.git.run(&outside, command, LIMIT).await {
                return ToolOutput::error(format!(
                    "went back to `{}`, but the worktree could not be removed: {message}",
                    active.original.display()
                ));
            }
            if let Err(message) = this
                .git
                .run(&outside, to_args(&["branch", "-D", &active.branch]), LIMIT)
                .await
            {
                left = format!(" The branch `{}` could not be deleted: {message}", active.branch);
            }
            return ToolOutput::text(format!(
                "Back in `{}`. The worktree and its branch `{}` are removed.{left}",
                active.original.display(),
                active.branch
            ));
        }
        ToolOutput::text(format!(
            "Back in `{}`. The worktree `{}` and its branch `{}` are kept.",
            active.original.display(),
            active.path.display(),
            active.branch
        ))
    }
}

/// How many commits of `branch` no other local branch has.
async fn unmerged_commits(git: &Git, ctx: &ToolContext, branch: &str) -> Result<u64, String> {
    let (listing, _) = git
        .run(
            ctx,
            to_args(&["for-each-ref", "--format=%(refname)", "refs/heads"]),
            LIMIT,
        )
        .await?;
    let own = format!("refs/heads/{branch}");
    let mut command = to_args(&["rev-list", "--count", &own, "--not"]);
    command.extend(
        listing
            .lines()
            .map(str::trim)
            .filter(|name| !name.is_empty() && *name != own)
            .map(OsString::from),
    );
    let (count, _) = git.run(ctx, command, LIMIT).await?;
    count
        .trim()
        .parse()
        .map_err(|_| format!("git said `{}` where a number was expected", count.trim()))
}

/// Keeps `.seshat/` out of the repository's status without touching a tracked file: a line in `.git/info/exclude`.
async fn exclude_from_git(ctx: &ToolContext, git: &Git) {
    let Ok((path, _)) = git
        .run(ctx, to_args(&["rev-parse", "--git-path", "info/exclude"]), LIMIT)
        .await
    else {
        return;
    };
    let path = PathBuf::from(path.trim());
    let path = if path.is_absolute() {
        path
    } else {
        ctx.working_dir.join(path)
    };
    let current = std::fs::read_to_string(&path).unwrap_or_default();
    if current
        .lines()
        .any(|line| line.trim() == "/.seshat/" || line.trim() == ".seshat/")
    {
        return;
    }
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let separator = if current.is_empty() || current.ends_with('\n') {
        ""
    } else {
        "\n"
    };
    let _ = std::fs::write(&path, format!("{current}{separator}/.seshat/\n"));
}

/// A name for the copy: given (letters, digits, `-`, `_`, at most 40) or made up.
fn slug(name: Option<&str>) -> Result<String, String> {
    if let Some(name) = name.map(str::trim).filter(|name| !name.is_empty()) {
        if name.len() > 40 || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            return Err("`name` is letters, digits, `-` and `_`, at most 40 characters".to_owned());
        }
        return Ok(name.to_owned());
    }
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    Ok(format!("wt-{:x}", nanos % 0xff_ffff))
}
