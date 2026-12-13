//! Git tools (feature `git`, 14.10f): `git_status`, `git_diff` and `git_log` (read-only), answers the model reads
//! without parsing `git`'s text, and `git_commit` and `git_branch`, which change the repository and so ask under the
//! `ask` mode. They run the `git` program through an [`Executor`] (the host, or a sandbox) with argv arguments, never a
//! shell; a path the model gives stays inside the working directory.
//!
//! Each call turns off what a repository's own configuration could make `git` run (`core.fsmonitor`, external diff
//! and text conversion drivers, a pager) and never asks for a password.

use std::ffi::OsString;
use std::sync::Arc;
use std::time::Duration;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use seshat_core_types::ErrorKind;

use seshat_agent_tools::{Tool, ToolContext, ToolOutput, Typed, TypedTool};
use seshat_tools_files::paths::resolve;
use seshat_tools_process::process::{Executor, HostExecutor, Outcome, ProcessCommand, Writable};

/// The names of the git tools, for a host that defers them behind `tool_search`.
pub const GIT_TOOLS: &[&str] = &["git_status", "git_diff", "git_log", "git_commit", "git_branch"];

/// The most bytes of a diff one call returns: the start and the end, the middle said to be left out.
const DIFF_LIMIT: usize = 32 * 1024;
/// The most bytes of `git status` or `git log` read: far more than the lists returned need.
const LIST_LIMIT: usize = 4 * 1024 * 1024;
/// The most entries of one list of `git_status`.
const MAX_ENTRIES: usize = 200;
/// The commits `git_log` returns by default, and at most.
const DEFAULT_COMMITS: usize = 20;
const MAX_COMMITS: usize = 200;
/// The longest commit body returned, in characters.
const MAX_BODY: usize = 2000;
/// The longest a `git` command may run.
const TIMEOUT: Duration = Duration::from_mins(1);

/// What the model is told when `git` did not run. Only a program that failed to start (a tool error) may be missing:
/// a sandbox that refused the command says why itself.
fn could_not_run(error: &seshat_core_types::Error) -> String {
    let hint = if error.kind() == ErrorKind::Tool {
        " (is it installed?)"
    } else {
        ""
    };
    format!("git could not be run{hint}: {}", error.message())
}

/// The git tools, running `git` through an executor.
#[derive(Clone)]
pub struct Git {
    executor: Arc<dyn Executor>,
    writable: Option<Writable>,
}

impl std::fmt::Debug for Git {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Git").finish_non_exhaustive()
    }
}

impl Default for Git {
    fn default() -> Self {
        Self::new()
    }
}

impl Git {
    /// The tools, running `git` on the host.
    #[must_use]
    pub fn new() -> Self {
        Self {
            executor: Arc::new(HostExecutor),
            writable: None,
        }
    }

    /// Runs `git` through `executor` (a sandbox) instead of on the host.
    #[must_use]
    pub fn with_executor(mut self, executor: Arc<dyn Executor>) -> Self {
        self.executor = executor;
        self
    }

    /// Gives each `git` command the folders it may write besides the working directory: a worktree's repository, say.
    #[must_use]
    pub fn with_writable(mut self, writable: Writable) -> Self {
        self.writable = Some(writable);
        self
    }

    /// `git_status`, `git_diff`, `git_log`, `git_commit` and `git_branch`.
    #[must_use]
    pub fn tools(&self) -> Vec<Arc<dyn Tool>> {
        vec![
            Arc::new(Typed::new(StatusTool(self.clone()))),
            Arc::new(Typed::new(DiffTool(self.clone()))),
            Arc::new(Typed::new(LogTool(self.clone()))),
            Arc::new(Typed::new(CommitTool(self.clone()))),
            Arc::new(Typed::new(BranchTool(self.clone()))),
        ]
    }

    /// Runs `git` with `args` in the working directory; its standard output, or a message for the model.
    ///
    /// Nothing goes to its standard input: a sandbox takes no input for a command (its protocol).
    pub(crate) async fn run(
        &self,
        ctx: &ToolContext,
        args: Vec<OsString>,
        limit: usize,
    ) -> Result<(String, u64), String> {
        let command = ProcessCommand::new("git", ctx.working_dir())
            .args([
                "--no-pager",
                "-c",
                "core.quotepath=off",
                "-c",
                "color.ui=never",
                "-c",
                "core.fsmonitor=false",
            ])
            .args(args)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("LC_ALL", "C")
            .timeout(TIMEOUT)
            .output_limit(limit)
            .writable(self.writable.as_ref().map(Writable::folders).unwrap_or_default());
        let output = self
            .executor
            .execute(&command, &ctx.cancel)
            .await
            .map_err(|error| could_not_run(&error))?;
        let refused = if output.violations.is_empty() {
            String::new()
        } else {
            format!(" [refused by the sandbox] {}", output.violations.join("; "))
        };
        match output.outcome {
            Outcome::TimedOut => Err(format!(
                "git ran past {} seconds and was stopped{refused}",
                TIMEOUT.as_secs()
            )),
            Outcome::Exited { code: Some(0) } => Ok((output.stdout, output.stdout_omitted)),
            Outcome::Exited { code } => {
                let said = output.stderr.trim();
                let said = if said.is_empty() { output.stdout.trim() } else { said };
                Err(match code {
                    Some(code) => format!("git failed (exit {code}): {said}{refused}"),
                    None => format!("git was stopped: {said}{refused}"),
                })
            }
            _ => Err(format!("git ended in a way this build does not know{refused}")),
        }
    }
}

/// The path the model gave, as a pathspec relative to the working directory.
fn pathspec(ctx: &ToolContext, path: Option<&str>) -> Result<Option<String>, String> {
    match path.map(str::trim).filter(|path| !path.is_empty()) {
        None => Ok(None),
        Some(path) => resolve(ctx.working_dir(), path).map(|target| Some(target.shown())),
    }
}

/// A revision the model gave: never read as an option.
pub(crate) fn revision(value: &str, what: &str) -> Result<String, String> {
    let value = value.trim();
    if value.is_empty() || value.starts_with('-') {
        return Err(format!(
            "`{what}` must be a commit, a branch or a tag, and cannot start with `-`"
        ));
    }
    Ok(value.to_owned())
}

pub(crate) fn to_args(args: &[&str]) -> Vec<OsString> {
    args.iter().map(OsString::from).collect()
}

// ---- git_status ----

/// The arguments of `git_status`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StatusArgs {
    /// Limit the status to this file or folder of the working directory. Default: the whole repository.
    #[serde(default)]
    pub path: Option<String>,
}

/// One changed file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Change {
    /// Its path, from the repository's root.
    pub path: String,
    /// `modified`, `added`, `deleted`, `renamed`, `copied` or `type_changed`.
    pub kind: &'static str,
    /// The path it had, for a rename or a copy.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
}

/// The state of a repository, as `git_status` answers it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Status {
    /// The branch checked out; none when the head is detached.
    pub branch: Option<String>,
    /// The commit checked out, abbreviated; none before the first commit.
    pub commit: Option<String>,
    /// The branch it tracks.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upstream: Option<String>,
    /// Commits it has that its upstream has not.
    pub ahead: u64,
    /// Commits its upstream has that it has not.
    pub behind: u64,
    /// Changes staged for the next commit.
    pub staged: Vec<Change>,
    /// Changes in the working tree, not staged.
    pub unstaged: Vec<Change>,
    /// Files git does not track (a folder of them is one entry, ending in `/`).
    pub untracked: Vec<String>,
    /// Files with a merge conflict.
    pub conflicted: Vec<String>,
    /// Entries of the lists above left out past 200 each.
    #[serde(skip_serializing_if = "is_zero")]
    pub left_out: usize,
    /// Nothing staged, changed, untracked or in conflict.
    pub clean: bool,
}

#[allow(clippy::trivially_copy_pass_by_ref)] // serde's `skip_serializing_if` passes a reference.
fn is_zero(value: &usize) -> bool {
    *value == 0
}

fn kind(code: char) -> Option<&'static str> {
    Some(match code {
        'M' => "modified",
        'A' => "added",
        'D' => "deleted",
        'R' => "renamed",
        'C' => "copied",
        'T' => "type_changed",
        _ => return None,
    })
}

/// Reads `git status --porcelain=v2 --branch -z`.
fn parse_status(text: &str) -> Status {
    let mut status = Status::default();
    let mut left_out = 0;
    let mut push = |list: &mut Vec<Change>, change: Change| {
        if list.len() < MAX_ENTRIES {
            list.push(change);
        } else {
            left_out += 1;
        }
    };
    let mut plain = Vec::new();
    let mut fields = text.split('\0');
    while let Some(record) = fields.next() {
        if let Some(header) = record.strip_prefix("# ") {
            let (key, value) = header.split_once(' ').unwrap_or((header, ""));
            match key {
                "branch.oid" if value != "(initial)" => status.commit = Some(value.chars().take(7).collect()),
                "branch.head" if value != "(detached)" => status.branch = Some(value.to_owned()),
                "branch.upstream" => status.upstream = Some(value.to_owned()),
                "branch.ab" => {
                    for part in value.split(' ') {
                        if let Some(n) = part.strip_prefix('+') {
                            status.ahead = n.parse().unwrap_or(0);
                        } else if let Some(n) = part.strip_prefix('-') {
                            status.behind = n.parse().unwrap_or(0);
                        }
                    }
                }
                _ => {}
            }
            continue;
        }
        let mut parts = record.splitn(2, ' ');
        let tag = parts.next().unwrap_or("");
        let rest = parts.next().unwrap_or("");
        match tag {
            // `1 XY sub mH mI mW hH hI path`; `2 XY sub mH mI mW hH hI score path`, then the old path as the next field.
            "1" | "2" => {
                let skip = if tag == "1" { 7 } else { 8 };
                let mut columns = rest.splitn(skip + 1, ' ');
                let xy: Vec<char> = columns.next().unwrap_or("").chars().collect();
                let path = columns.nth(skip - 1).unwrap_or("").to_owned();
                let from = if tag == "2" {
                    fields.next().map(str::to_owned)
                } else {
                    None
                };
                if let Some(kind) = xy.first().copied().and_then(kind) {
                    let from = if matches!(kind, "renamed" | "copied") {
                        from.clone()
                    } else {
                        None
                    };
                    push(
                        &mut status.staged,
                        Change {
                            path: path.clone(),
                            kind,
                            from,
                        },
                    );
                }
                if let Some(kind) = xy.get(1).copied().and_then(kind) {
                    push(&mut status.unstaged, Change { path, kind, from: None });
                }
            }
            // `u XY sub m1 m2 m3 mW h1 h2 h3 path`
            "u" => {
                let path = rest.splitn(10, ' ').nth(9).unwrap_or("").to_owned();
                plain.push(("conflicted", path));
            }
            "?" => plain.push(("untracked", rest.to_owned())),
            _ => {}
        }
    }
    for (list, path) in plain {
        let list = if list == "untracked" {
            &mut status.untracked
        } else {
            &mut status.conflicted
        };
        if list.len() < MAX_ENTRIES {
            list.push(path);
        } else {
            left_out += 1;
        }
    }
    status.left_out = left_out;
    status.clean = status.staged.is_empty()
        && status.unstaged.is_empty()
        && status.untracked.is_empty()
        && status.conflicted.is_empty()
        && left_out == 0;
    status
}

struct StatusTool(Git);

impl TypedTool for StatusTool {
    type Args = StatusArgs;

    fn name(&self) -> &'static str {
        "git_status"
    }

    fn read_only(&self) -> bool {
        true
    }

    fn description(&self) -> &'static str {
        "Show the state of the git repository of the working directory, as JSON: the branch (none when detached), the \
         commit, the upstream with how far ahead and behind, the files staged, changed and not staged, untracked, and \
         in conflict (each with its kind: modified, added, deleted, renamed with `from`), and `clean`. Use it before \
         committing or to see what changed, instead of running git status in a shell."
    }

    async fn run(&self, args: StatusArgs, ctx: &ToolContext) -> ToolOutput {
        let spec = match pathspec(ctx, args.path.as_deref()) {
            Ok(spec) => spec,
            Err(message) => return ToolOutput::error(message),
        };
        let mut command = to_args(&["status", "--porcelain=v2", "--branch", "-z", "--untracked-files=normal"]);
        if let Some(spec) = spec {
            command.extend(to_args(&["--", &spec]));
        }
        match self.0.run(ctx, command, LIST_LIMIT).await {
            Ok((text, _)) => ToolOutput::json(&parse_status(&text)),
            Err(message) => ToolOutput::error(message),
        }
    }
}

// ---- git_diff ----

/// The arguments of `git_diff`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DiffArgs {
    /// Limit the diff to this file or folder of the working directory.
    #[serde(default)]
    pub path: Option<String>,
    /// Show what is staged for the next commit (the index against HEAD) instead of the changes not staged.
    #[serde(default)]
    pub staged: bool,
    /// Compare against this commit, branch or tag instead (the working tree against it), or between two (`a..b`).
    #[serde(default)]
    pub base: Option<String>,
    /// Only the files changed and their line counts, not the changes themselves.
    #[serde(default)]
    pub stat_only: bool,
}

struct DiffTool(Git);

impl TypedTool for DiffTool {
    type Args = DiffArgs;

    fn name(&self) -> &'static str {
        "git_diff"
    }

    fn read_only(&self) -> bool {
        true
    }

    fn description(&self) -> &'static str {
        "Show changes in the git repository of the working directory, as a unified diff: by default the changes not \
         staged; `staged` for what the next commit holds; `base` to compare with a commit or branch (or `a..b` \
         between two). `path` limits it to a file or folder, `stat_only` gives the files and their counts. A long \
         diff is cut in the middle, which is said: narrow it with `path`."
    }

    async fn run(&self, args: DiffArgs, ctx: &ToolContext) -> ToolOutput {
        let spec = match pathspec(ctx, args.path.as_deref()) {
            Ok(spec) => spec,
            Err(message) => return ToolOutput::error(message),
        };
        let mut command = to_args(&["diff", "--no-ext-diff", "--no-textconv"]);
        let mut compared = String::from("the working tree against the index (changes not staged)");
        if args.staged {
            command.push("--cached".into());
            compared = String::from("the index against HEAD (what is staged)");
        }
        if let Some(base) = args.base.as_deref().filter(|base| !base.trim().is_empty()) {
            let base = match revision(base, "base") {
                Ok(base) => base,
                Err(message) => return ToolOutput::error(message),
            };
            compared = if base.contains("..") {
                base.clone()
            } else if args.staged {
                format!("the index against {base}")
            } else {
                format!("the working tree against {base}")
            };
            command.push(base.into());
        }
        if args.stat_only {
            command.extend(to_args(&["--stat", "--summary"]));
        }
        if let Some(spec) = &spec {
            command.extend(to_args(&["--", spec]));
        }
        match self.0.run(ctx, command, DIFF_LIMIT).await {
            Ok((text, _)) if text.trim().is_empty() => ToolOutput::text(format!("No changes: {compared}.")),
            Ok((text, omitted)) => {
                let cut = if omitted > 0 {
                    format!(
                        "\n[the diff was cut: {omitted} bytes in the middle are not shown; narrow it with `path` or \
                         use `stat_only`]"
                    )
                } else {
                    String::new()
                };
                ToolOutput::text(format!("Diff of {compared}:\n{text}{cut}"))
            }
            Err(message) => ToolOutput::error(message),
        }
    }
}

// ---- git_log ----

/// The arguments of `git_log`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LogArgs {
    /// Only the commits that touch this file or folder of the working directory.
    #[serde(default)]
    pub path: Option<String>,
    /// The commit, branch, tag or range (`a..b`) to walk. Default: HEAD.
    #[serde(default)]
    pub revision: Option<String>,
    /// How many commits. Default 20, at most 200.
    #[serde(default)]
    pub limit: Option<usize>,
    /// Only the commits whose author name or email contains this.
    #[serde(default)]
    pub author: Option<String>,
    /// Only the commits whose message matches this pattern.
    #[serde(default)]
    pub grep: Option<String>,
    /// Only the commits after this date (`2026-01-31`, `2 weeks ago`).
    #[serde(default)]
    pub since: Option<String>,
}

/// One commit, as `git_log` answers it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Commit {
    /// Its full hash.
    pub hash: String,
    /// Its abbreviated hash.
    pub short: String,
    /// Its author, `name <email>`.
    pub author: String,
    /// When it was authored, ISO 8601.
    pub date: String,
    /// The first line of its message.
    pub subject: String,
    /// The rest of its message, cut at 2000 characters.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub body: String,
}

/// Fields split by the unit separator, commits by the record separator: neither is in a commit message.
const LOG_FORMAT: &str = "--format=%H%x1f%h%x1f%an <%ae>%x1f%aI%x1f%s%x1f%b%x1e";

/// Reads the records `git log` wrote with [`LOG_FORMAT`].
fn parse_log(text: &str) -> Vec<Commit> {
    text.split('\u{1e}')
        .filter_map(|record| {
            let record = record.trim_start_matches(['\n', '\r']);
            let mut fields = record.split('\u{1f}');
            let hash = fields.next()?.trim();
            if hash.is_empty() {
                return None;
            }
            let short = fields.next()?.to_owned();
            let author = fields.next()?.to_owned();
            let date = fields.next()?.to_owned();
            let subject = fields.next()?.to_owned();
            let body = fields.next().unwrap_or("").trim();
            let body = if body.chars().count() > MAX_BODY {
                format!("{}...", body.chars().take(MAX_BODY).collect::<String>())
            } else {
                body.to_owned()
            };
            Some(Commit {
                hash: hash.to_owned(),
                short,
                author,
                date,
                subject,
                body,
            })
        })
        .collect()
}

struct LogTool(Git);

impl TypedTool for LogTool {
    type Args = LogArgs;

    fn name(&self) -> &'static str {
        "git_log"
    }

    fn read_only(&self) -> bool {
        true
    }

    fn description(&self) -> &'static str {
        "List commits of the git repository of the working directory, newest first, as JSON (hash, short hash, \
         author, ISO date, subject, body): 20 by default, at most 200. Filter by `path`, `revision` (a branch, tag or \
         `a..b`), `author`, `grep` (the message) or `since` (a date)."
    }

    async fn run(&self, args: LogArgs, ctx: &ToolContext) -> ToolOutput {
        let spec = match pathspec(ctx, args.path.as_deref()) {
            Ok(spec) => spec,
            Err(message) => return ToolOutput::error(message),
        };
        let limit = args.limit.unwrap_or(DEFAULT_COMMITS).clamp(1, MAX_COMMITS);
        let mut command = to_args(&["log", LOG_FORMAT, "--no-show-signature"]);
        command.push(format!("--max-count={limit}").into());
        let filters = [
            ("--author", &args.author),
            ("--grep", &args.grep),
            ("--since", &args.since),
        ];
        for (flag, value) in filters {
            if let Some(value) = value.as_deref().map(str::trim).filter(|value| !value.is_empty()) {
                command.push(format!("{flag}={value}").into());
            }
        }
        if let Some(given) = args.revision.as_deref().filter(|given| !given.trim().is_empty()) {
            match revision(given, "revision") {
                Ok(given) => command.push(given.into()),
                Err(message) => return ToolOutput::error(message),
            }
        }
        command.push("--".into());
        if let Some(spec) = &spec {
            command.push(spec.into());
        }
        match self.0.run(ctx, command, LIST_LIMIT).await {
            Ok((text, _)) => {
                let commits = parse_log(&text);
                ToolOutput::json(&serde_json::json!({"count": commits.len(), "commits": commits}))
            }
            Err(message) => ToolOutput::error(message),
        }
    }
}

// ---- git_commit ----

/// The most bytes of git's own answer to a commit or a branch change.
const SHORT_LIMIT: usize = 64 * 1024;

/// The arguments of `git_commit`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CommitArgs {
    /// The commit message: a subject line, then a blank line and a body if there is one.
    pub message: String,
    /// Files or folders of the working directory to stage first (new files included). Without them, and without
    /// `all`, what is already staged is committed.
    #[serde(default)]
    pub paths: Vec<String>,
    /// Stage every change to a tracked file first (new files are left out). Not with `paths`.
    #[serde(default)]
    pub all: bool,
}

struct CommitTool(Git);

impl TypedTool for CommitTool {
    type Args = CommitArgs;

    fn name(&self) -> &'static str {
        "git_commit"
    }

    fn description(&self) -> &'static str {
        "Commit in the git repository of the working directory: stage the `paths` given first (new files included), \
         or every change to tracked files with `all`, or commit what is already staged. The repository's hooks run; \
         nothing is amended. Answers the new commit's hash, its branch and the files and lines changed. Check with \
         git_status and git_diff first; it does not push."
    }

    async fn run(&self, args: CommitArgs, ctx: &ToolContext) -> ToolOutput {
        let message = args.message.trim();
        if message.is_empty() {
            return ToolOutput::error("`message` cannot be empty");
        }
        if args.all && !args.paths.is_empty() {
            return ToolOutput::error("give `paths` or `all`, not both");
        }
        let mut specs = Vec::new();
        for path in &args.paths {
            match pathspec(ctx, Some(path)) {
                Ok(Some(spec)) => specs.push(spec),
                Ok(None) => return ToolOutput::error("a path in `paths` is empty"),
                Err(message) => return ToolOutput::error(message),
            }
        }
        if !specs.is_empty() {
            let mut add = to_args(&["add", "--"]);
            add.extend(specs.iter().map(OsString::from));
            if let Err(message) = self.0.run(ctx, add, SHORT_LIMIT).await {
                return ToolOutput::error(message);
            }
        } else if args.all
            && let Err(message) = self.0.run(ctx, to_args(&["add", "--update"]), SHORT_LIMIT).await
        {
            return ToolOutput::error(message);
        }
        // The message is the value of one `--message=` argument: no line of it can be read as an option, and nothing
        // goes to standard input, which a sandbox does not pass on.
        let summary = match self
            .0
            .run(
                ctx,
                vec![OsString::from("commit"), OsString::from(format!("--message={message}"))],
                SHORT_LIMIT,
            )
            .await
        {
            Ok((text, _)) => text,
            Err(message) => return ToolOutput::error(message),
        };
        let hash = match self.0.run(ctx, to_args(&["rev-parse", "HEAD"]), SHORT_LIMIT).await {
            Ok((text, _)) => text.trim().to_owned(),
            Err(message) => return ToolOutput::error(message),
        };
        let branch = self
            .0
            .run(ctx, to_args(&["branch", "--show-current"]), SHORT_LIMIT)
            .await
            .map(|(text, _)| text.trim().to_owned())
            .unwrap_or_default();
        ToolOutput::json(&serde_json::json!({
            "hash": hash,
            "short": hash.chars().take(7).collect::<String>(),
            "branch": if branch.is_empty() { None } else { Some(branch) },
            "summary": summary.trim(),
        }))
    }
}

// ---- git_branch ----

/// What `git_branch` does.
#[derive(Clone, Copy, Debug, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BranchAction {
    /// List the local branches.
    List,
    /// Create a branch.
    Create,
    /// Check a branch out.
    Switch,
}

/// The arguments of `git_branch`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BranchArgs {
    /// `list`, `create` or `switch`.
    pub action: BranchAction,
    /// The branch to create or switch to.
    #[serde(default)]
    pub name: Option<String>,
    /// For `create`: the commit, branch or tag it starts from. Default: HEAD.
    #[serde(default)]
    pub start: Option<String>,
    /// For `create`: check the new branch out too.
    #[serde(default)]
    pub switch: bool,
}

/// One local branch, as `git_branch` lists it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Branch {
    /// Its name.
    pub name: String,
    /// Its commit, abbreviated.
    pub commit: String,
    /// The branch it tracks.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upstream: Option<String>,
    /// Whether it is checked out.
    pub current: bool,
}

/// Reads `git branch --format` lines written with [`BRANCH_FORMAT`]; a detached head is not a branch.
fn parse_branches(text: &str) -> Vec<Branch> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.split('\u{1f}');
            let current = fields.next()? == "*";
            let name = fields.next()?.to_owned();
            if name.is_empty() || name.starts_with('(') {
                return None;
            }
            let commit = fields.next().unwrap_or("").to_owned();
            let upstream = fields.next().filter(|upstream| !upstream.is_empty()).map(str::to_owned);
            Some(Branch {
                name,
                commit,
                upstream,
                current,
            })
        })
        .collect()
}

const BRANCH_FORMAT: &str = "--format=%(HEAD)%1f%(refname:short)%1f%(objectname:short)%1f%(upstream:short)";

/// A branch name the model gave: never read as an option.
fn branch_name(name: Option<&str>) -> Result<String, String> {
    match name.map(str::trim).filter(|name| !name.is_empty()) {
        None => Err("`name` is needed".to_owned()),
        Some(name) if name.starts_with('-') => Err("`name` cannot start with `-`".to_owned()),
        Some(name) => Ok(name.to_owned()),
    }
}

struct BranchTool(Git);

impl TypedTool for BranchTool {
    type Args = BranchArgs;

    fn name(&self) -> &'static str {
        "git_branch"
    }

    fn description(&self) -> &'static str {
        "Branches of the git repository of the working directory: `list` the local ones (with their commit, upstream \
         and which is checked out), `create` one (`name`, from `start` or HEAD; with `switch`, checked out too), or \
         `switch` to one. Switching never discards changes: git refuses when they would be lost. git_status says the \
         current branch without this tool."
    }

    async fn run(&self, args: BranchArgs, ctx: &ToolContext) -> ToolOutput {
        let git = &self.0;
        match args.action {
            BranchAction::List => {
                let mut command = to_args(&["branch", "--list"]);
                command.push(BRANCH_FORMAT.into());
                match git.run(ctx, command, LIST_LIMIT).await {
                    Ok((text, _)) => {
                        let branches = parse_branches(&text);
                        let current = branches
                            .iter()
                            .find(|branch| branch.current)
                            .map(|branch| branch.name.clone());
                        ToolOutput::json(&serde_json::json!({"current": current, "branches": branches}))
                    }
                    Err(message) => ToolOutput::error(message),
                }
            }
            BranchAction::Create => {
                let name = match branch_name(args.name.as_deref()) {
                    Ok(name) => name,
                    Err(message) => return ToolOutput::error(message),
                };
                let start = match args.start.as_deref().filter(|start| !start.trim().is_empty()) {
                    None => None,
                    Some(start) => match revision(start, "start") {
                        Ok(start) => Some(start),
                        Err(message) => return ToolOutput::error(message),
                    },
                };
                let mut command = if args.switch {
                    to_args(&["switch", "-c", &name])
                } else {
                    to_args(&["branch", &name])
                };
                if let Some(start) = &start {
                    command.push(start.into());
                }
                match git.run(ctx, command, SHORT_LIMIT).await {
                    Ok(_) => ToolOutput::text(format!(
                        "Created branch `{name}` from {}{}.",
                        start.as_deref().unwrap_or("HEAD"),
                        if args.switch { " and switched to it" } else { "" }
                    )),
                    Err(message) => ToolOutput::error(message),
                }
            }
            BranchAction::Switch => {
                let name = match branch_name(args.name.as_deref()) {
                    Ok(name) => name,
                    Err(message) => return ToolOutput::error(message),
                };
                match git.run(ctx, to_args(&["switch", &name]), SHORT_LIMIT).await {
                    Ok(_) => ToolOutput::text(format!("Switched to branch `{name}`.")),
                    Err(message) => ToolOutput::error(message),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use seshat_core_types::{Error, ErrorKind};

    use super::{branch_name, could_not_run, parse_branches, parse_log, parse_status, revision};

    #[test]
    fn only_a_program_that_did_not_start_is_asked_about() {
        let missing = Error::new(ErrorKind::Tool, "`git` could not be started");
        assert_eq!(
            could_not_run(&missing),
            "git could not be run (is it installed?): `git` could not be started"
        );
        let refused = Error::new(ErrorKind::Unavailable, "the sandbox refused the command");
        assert_eq!(
            could_not_run(&refused),
            "git could not be run: the sandbox refused the command"
        );
    }

    #[test]
    fn a_status_is_read_from_porcelain_v2() {
        let text = "# branch.oid 0123456789abcdef\0# branch.head main\0# branch.upstream origin/main\0# branch.ab +2 -1\0\
                    1 M. N... 100644 100644 100644 aaa bbb staged.txt\0\
                    1 .M N... 100644 100644 100644 aaa aaa changed.txt\0\
                    1 MD N... 100644 100644 000000 aaa bbb both.txt\0\
                    2 R. N... 100644 100644 100644 aaa aaa R100 new name.txt\0old name.txt\0\
                    u UU N... 100644 100644 100644 100644 aaa bbb ccc conflict.txt\0\
                    ? notes/\0? a b.txt\0";
        let status = parse_status(text);
        assert_eq!(status.branch.as_deref(), Some("main"));
        assert_eq!(status.commit.as_deref(), Some("0123456"));
        assert_eq!(status.upstream.as_deref(), Some("origin/main"));
        assert_eq!((status.ahead, status.behind), (2, 1));
        let staged: Vec<_> = status
            .staged
            .iter()
            .map(|c| (c.path.as_str(), c.kind, c.from.as_deref()))
            .collect();
        assert_eq!(
            staged,
            [
                ("staged.txt", "modified", None),
                ("both.txt", "modified", None),
                ("new name.txt", "renamed", Some("old name.txt")),
            ]
        );
        let unstaged: Vec<_> = status.unstaged.iter().map(|c| (c.path.as_str(), c.kind)).collect();
        assert_eq!(unstaged, [("changed.txt", "modified"), ("both.txt", "deleted")]);
        assert_eq!(status.untracked, ["notes/", "a b.txt"]);
        assert_eq!(status.conflicted, ["conflict.txt"]);
        assert!(!status.clean);
    }

    #[test]
    fn a_new_or_detached_repository_has_no_branch_or_commit() {
        let status = parse_status("# branch.oid (initial)\0# branch.head main\0");
        assert_eq!((status.branch.as_deref(), status.commit), (Some("main"), None));
        assert!(status.clean);
        let status = parse_status("# branch.oid 0123456789\0# branch.head (detached)\0");
        assert_eq!((status.branch, status.commit.as_deref()), (None, Some("0123456")));
    }

    #[test]
    fn long_lists_are_cut_and_say_so() {
        let text = (0..250).map(|n| format!("? f{n}")).collect::<Vec<_>>().join("\0");
        let status = parse_status(&text);
        assert_eq!((status.untracked.len(), status.left_out), (200, 50));
        assert!(!status.clean);
    }

    #[test]
    fn commits_are_read_from_their_separators() {
        let text = "abc\u{1f}a\u{1f}Ana <ana@x>\u{1f}2026-11-20T10:00:00+01:00\u{1f}First\u{1f}\u{1e}\n\
                    def\u{1f}d\u{1f}Bo <bo@x>\u{1f}2026-11-19T10:00:00+01:00\u{1f}Second\u{1f}Why\nit changed\n\u{1e}\n";
        let commits = parse_log(text);
        assert_eq!(commits.len(), 2);
        assert_eq!((commits[0].subject.as_str(), commits[0].body.as_str()), ("First", ""));
        assert_eq!(commits[1].author, "Bo <bo@x>");
        assert_eq!(commits[1].body, "Why\nit changed");
    }

    #[test]
    fn a_revision_is_never_an_option() {
        assert!(revision("--output=/tmp/x", "base").is_err());
        assert!(revision("  ", "base").is_err());
        assert_eq!(revision(" main..topic ", "base").unwrap(), "main..topic");
    }

    #[test]
    fn branches_are_read_and_a_detached_head_is_not_one() {
        let text = "*\u{1f}main\u{1f}abc1234\u{1f}origin/main\n \u{1f}topic\u{1f}def5678\u{1f}\n\
                    *\u{1f}(HEAD detached at abc1234)\u{1f}abc1234\u{1f}\n";
        let branches = parse_branches(text);
        assert_eq!(branches.len(), 2);
        assert!(branches[0].current && branches[0].upstream.as_deref() == Some("origin/main"));
        assert!(!branches[1].current && branches[1].upstream.is_none());
    }

    #[test]
    fn a_branch_name_is_never_an_option() {
        assert!(branch_name(Some("-D")).is_err());
        assert!(branch_name(None).is_err());
        assert_eq!(branch_name(Some(" topic ")).unwrap(), "topic");
    }
}
