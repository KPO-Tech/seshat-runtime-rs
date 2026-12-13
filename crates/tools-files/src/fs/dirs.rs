//! `list_dir` and `glob`.

use std::fmt::Write as _;
use std::time::SystemTime;

use globset::GlobBuilder;
use schemars::JsonSchema;
use serde::Deserialize;
use tokio_util::sync::CancellationToken;

use super::text::{FileStates, OutOfReach};
use crate::paths::{Target, blocking, shown, walk};
use seshat_agent_tools::{ToolContext, ToolOutput, TypedTool};

/// Arguments of `list_dir`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListDirArgs {
    /// The directory, relative to the working directory. Default: the working directory.
    pub path: Option<String>,
}

/// Lists a directory.
#[derive(Clone, Debug)]
pub struct ListDir {
    /// The most entries one call returns.
    pub max_entries: usize,
    states: FileStates,
}

impl Default for ListDir {
    fn default() -> Self {
        Self {
            max_entries: 1000,
            states: FileStates::default(),
        }
    }
}

impl ListDir {
    /// The tool, leaving out the folders `states` keeps out of reach.
    #[must_use]
    pub fn with_states(mut self, states: FileStates) -> Self {
        self.states = states;
        self
    }
}

impl TypedTool for ListDir {
    type Args = ListDirArgs;

    fn name(&self) -> &'static str {
        "list_dir"
    }

    fn read_only(&self) -> bool {
        true
    }

    fn description(&self) -> &'static str {
        "List a directory of the working directory, sorted by name: `/` follows a directory, `@` a link."
    }

    async fn run(&self, args: ListDirArgs, ctx: &ToolContext) -> ToolOutput {
        let wanted = args.path.iter().map(|path| (path.clone(), false)).collect();
        if let Err(refused) = self.states.ask_for(ctx, wanted).await {
            return refused;
        }
        let max = self.max_entries;
        let root = ctx.working_dir.clone();
        let states = self.states.clone();
        blocking(
            move || match states.resolve(&root, args.path.as_deref().unwrap_or("."), false) {
                Ok(target) => match states.reach(&target.root, &target.path, &target.shown()) {
                    Ok(()) => list(&target, max, &states.out_of_reach(&target.root)),
                    Err(refused) => ToolOutput::error(refused),
                },
                Err(message) => ToolOutput::error(message),
            },
        )
        .await
    }
}

fn list(target: &Target, max: usize, out: &OutOfReach) -> ToolOutput {
    let shown = target.shown();
    let entries = match std::fs::read_dir(&target.path) {
        Ok(entries) => entries,
        Err(_) if target.path.is_file() => {
            return ToolOutput::error(format!("`{shown}` is a file; use read_file to read it"));
        }
        Err(error) => return ToolOutput::error(format!("`{shown}` could not be listed: {error}")),
    };
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .filter(|entry| !out.covers(&entry.path()))
        .map(|entry| {
            let mut name = entry.file_name().to_string_lossy().into_owned();
            match entry.file_type() {
                Ok(kind) if kind.is_symlink() => name.push('@'),
                Ok(kind) if kind.is_dir() => name.push('/'),
                _ => {}
            }
            name
        })
        .collect();
    if names.is_empty() {
        return ToolOutput::text(format!("(`{shown}` is empty)"));
    }
    names.sort_unstable();
    let total = names.len();
    let mut out = names.into_iter().take(max).collect::<Vec<_>>().join("\n");
    if total > max {
        let _ = write!(out, "\n[... {} more entries]", total - max);
    }
    ToolOutput::text(out)
}

/// Arguments of `glob`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct GlobArgs {
    /// A glob matched against paths relative to `path`: `*` stays within a directory, `**` crosses directories, as in
    /// `**/*.rs` or `src/*.toml`.
    pub pattern: String,
    /// The directory to search, relative to the working directory. Default: the working directory.
    pub path: Option<String>,
}

/// Finds files by name.
#[derive(Clone, Debug)]
pub struct Glob {
    /// The most paths one call returns.
    pub max_results: usize,
    states: FileStates,
}

impl Default for Glob {
    fn default() -> Self {
        Self {
            max_results: 100,
            states: FileStates::default(),
        }
    }
}

impl Glob {
    /// The tool, leaving out the folders `states` keeps out of reach.
    #[must_use]
    pub fn with_states(mut self, states: FileStates) -> Self {
        self.states = states;
        self
    }
}

impl TypedTool for Glob {
    type Args = GlobArgs;

    fn name(&self) -> &'static str {
        "glob"
    }

    fn read_only(&self) -> bool {
        true
    }

    fn description(&self) -> &'static str {
        "Find files of the working directory whose path matches a glob, newest first. Files ignored by .gitignore \
         and the .git directory are skipped; links are not followed. Paths come relative to the working directory."
    }

    async fn run(&self, args: GlobArgs, ctx: &ToolContext) -> ToolOutput {
        let wanted = args.path.iter().map(|path| (path.clone(), false)).collect();
        if let Err(refused) = self.states.ask_for(ctx, wanted).await {
            return refused;
        }
        let max = self.max_results;
        let root = ctx.working_dir.clone();
        let cancel = ctx.cancel.clone();
        let states = self.states.clone();
        blocking(
            move || match states.resolve(&root, args.path.as_deref().unwrap_or("."), false) {
                Ok(target) => match states.reach(&target.root, &target.path, &target.shown()) {
                    Ok(()) => glob(&target, &args.pattern, max, &cancel, states.out_of_reach(&target.root)),
                    Err(refused) => ToolOutput::error(refused),
                },
                Err(message) => ToolOutput::error(message),
            },
        )
        .await
    }
}

fn glob(target: &Target, pattern: &str, max: usize, cancel: &CancellationToken, out: OutOfReach) -> ToolOutput {
    let matcher = match GlobBuilder::new(pattern).literal_separator(true).build() {
        Ok(glob) => glob.compile_matcher(),
        Err(error) => return ToolOutput::error(format!("`{pattern}` is not a valid glob: {error}")),
    };
    if !target.path.is_dir() {
        return ToolOutput::error(format!("`{}` is not a directory", target.shown()));
    }
    let mut found: Vec<(SystemTime, String)> = Vec::new();
    for entry in walk(&target.path, out) {
        if cancel.is_cancelled() {
            return ToolOutput::error("the search was cancelled");
        }
        let Ok(entry) = entry else { continue };
        if !entry.file_type().is_some_and(|kind| kind.is_file()) {
            continue;
        }
        let Ok(relative) = entry.path().strip_prefix(&target.path) else {
            continue;
        };
        if matcher.is_match(relative) {
            let modified = entry
                .metadata()
                .ok()
                .and_then(|meta| meta.modified().ok())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            found.push((modified, shown(&target.root, entry.path())));
        }
    }
    if found.is_empty() {
        return ToolOutput::text(format!("no file matches `{pattern}`"));
    }
    // Newest first; the name breaks ties so the order is stable.
    found.sort_unstable_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let total = found.len();
    let mut out = found
        .into_iter()
        .take(max)
        .map(|(_, path)| path)
        .collect::<Vec<_>>()
        .join("\n");
    if total > max {
        let _ = write!(out, "\n[{} more matches; narrow the pattern]", total - max);
    }
    ToolOutput::text(out)
}
