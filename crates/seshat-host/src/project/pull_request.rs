//! The pull request of a workflow run (14.20d2): git by argv, the forge behind a trait.
//!
//! A run's change lives on a branch the host made from a clean tree. When the review approves, the host commits it with
//! the run's spec and log, and waits: pushing and opening the pull request are outward actions, the person's. The forge
//! is a [`PullRequests`] the host is given (the GitHub CLI by default), so tests use a fake and another forge can come.
//! Every command is a program and its arguments, never a shell string: the request only reaches git as an argument.

use std::future::Future;
use std::path::Path;
use std::pin::Pin;

use serde::{Deserialize, Serialize};
use seshat_core_types::{Error, ErrorKind};
use seshat_model_api::CancellationToken;
use seshat_tools_process::process::{ProcessCommand, run};

/// A pull request to open.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct NewPullRequest {
    /// The branch that holds the change, already pushed.
    pub branch: String,
    /// The branch it is meant for.
    pub base: String,
    /// Its title.
    pub title: String,
    /// Its description, in Markdown.
    pub body: String,
}

impl NewPullRequest {
    /// A pull request of `branch` into `base`.
    #[must_use]
    pub fn new(
        branch: impl Into<String>,
        base: impl Into<String>,
        title: impl Into<String>,
        body: impl Into<String>,
    ) -> Self {
        Self {
            branch: branch.into(),
            base: base.into(),
            title: title.into(),
            body: body.into(),
        }
    }
}

/// A pull request that exists.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct PullRequest {
    /// Its number on the forge.
    pub number: u64,
    /// Its address, for the person to open.
    pub url: String,
}

impl PullRequest {
    /// A pull request, by its number and its address.
    #[must_use]
    pub fn new(number: u64, url: impl Into<String>) -> Self {
        Self {
            number,
            url: url.into(),
        }
    }
}

/// Where a pull request stands on the forge.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum PullRequestState {
    /// Waiting for review or for a merge.
    Open,
    /// Merged, here or elsewhere.
    Merged,
    /// Closed without being merged.
    Closed,
}

/// What a forge does for a run, in the project's folder (the forge reads the remote from the repository).
pub type ForgeFuture<'a, T> = Pin<Box<dyn Future<Output = seshat_core_types::Result<T>> + Send + 'a>>;

/// A forge's pull requests. Implemented over the GitHub CLI by [`GitHubCli`]; a test gives a fake.
pub trait PullRequests: Send + Sync {
    /// Opens a pull request for a branch the remote already has.
    fn create<'a>(&'a self, dir: &'a Path, request: &'a NewPullRequest) -> ForgeFuture<'a, PullRequest>;
    /// Merges a pull request (a merge commit).
    fn merge<'a>(&'a self, dir: &'a Path, number: u64) -> ForgeFuture<'a, ()>;
    /// Where a pull request stands.
    fn state<'a>(&'a self, dir: &'a Path, number: u64) -> ForgeFuture<'a, PullRequestState>;
}

fn unavailable(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::Unavailable, message)
}

/// The GitHub CLI (`gh`), signed in by the person: `gh pr create`, `gh pr merge`, `gh pr view`.
#[derive(Clone, Copy, Debug, Default)]
pub struct GitHubCli;

/// What `gh` printed, or why it failed, in its own words.
async fn gh(dir: &Path, args: &[&str]) -> seshat_core_types::Result<String> {
    let command = ProcessCommand::new("gh", dir).args(args.iter().copied());
    let output = run(&command, &CancellationToken::new())
        .await
        .map_err(|e| unavailable(format!("the GitHub CLI could not run: {}", e.message())))?;
    if output.success() {
        return Ok(output.stdout.trim().to_owned());
    }
    let said = output.stderr.trim();
    Err(unavailable(if said.is_empty() {
        "the GitHub CLI failed (is `gh` installed and signed in? `gh auth login`)".to_owned()
    } else {
        said.lines().last().unwrap_or(said).to_owned()
    }))
}

/// The pull request number at the end of the address `gh pr create` prints (`https://github.com/o/r/pull/12`).
fn number_of(url: &str) -> Option<u64> {
    url.trim().rsplit('/').next()?.parse().ok()
}

impl PullRequests for GitHubCli {
    fn create<'a>(&'a self, dir: &'a Path, request: &'a NewPullRequest) -> ForgeFuture<'a, PullRequest> {
        Box::pin(async move {
            let printed = gh(
                dir,
                &[
                    "pr",
                    "create",
                    "--head",
                    &request.branch,
                    "--base",
                    &request.base,
                    "--title",
                    &request.title,
                    "--body",
                    &request.body,
                ],
            )
            .await?;
            // The address is the last line it prints.
            let url = printed.lines().last().unwrap_or_default().trim().to_owned();
            let number = number_of(&url)
                .ok_or_else(|| unavailable(format!("`gh` did not give a pull request address: {printed}")))?;
            Ok(PullRequest::new(number, url))
        })
    }

    fn merge<'a>(&'a self, dir: &'a Path, number: u64) -> ForgeFuture<'a, ()> {
        Box::pin(async move {
            gh(dir, &["pr", "merge", &number.to_string(), "--merge"]).await?;
            Ok(())
        })
    }

    fn state<'a>(&'a self, dir: &'a Path, number: u64) -> ForgeFuture<'a, PullRequestState> {
        Box::pin(async move {
            let printed = gh(
                dir,
                &["pr", "view", &number.to_string(), "--json", "state", "--jq", ".state"],
            )
            .await?;
            Ok(match printed.trim() {
                "MERGED" => PullRequestState::Merged,
                "CLOSED" => PullRequestState::Closed,
                _ => PullRequestState::Open,
            })
        })
    }
}

/// Runs `git args` in `dir` and gives what it printed (trimmed), or what it said when it failed.
///
/// # Errors
/// Git is missing, or the command failed: the message is git's own last line.
pub(crate) async fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let command = ProcessCommand::new("git", dir).args(args.iter().copied());
    let output = run(&command, &CancellationToken::new())
        .await
        .map_err(|e| format!("git could not run: {}", e.message()))?;
    if output.success() {
        return Ok(output.stdout.trim().to_owned());
    }
    let said = output.stderr.trim();
    let said = if said.is_empty() { output.stdout.trim() } else { said };
    Err(said.lines().last().unwrap_or("git failed").to_owned())
}

/// A branch name from a request: `seshat/` and up to six of its words (ASCII letters and digits), then the run's tail.
pub(crate) fn branch_name(request: &str, run: &str) -> String {
    let words: Vec<String> = request
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .take(6)
        .map(str::to_ascii_lowercase)
        .collect();
    let mut slug = words.join("-");
    slug.truncate(40);
    let slug = slug.trim_end_matches('-');
    let slug = if slug.is_empty() { "change" } else { slug };
    let tail: String = run
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect::<Vec<_>>()
        .iter()
        .rev()
        .take(6)
        .rev()
        .collect();
    format!("seshat/{slug}-{tail}")
}

/// A one-line title from a request: its first line, cut to 72 characters.
pub(crate) fn title_of(request: &str) -> String {
    let line = request
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("Change");
    let mut title: String = line.chars().take(72).collect();
    if line.chars().count() > 72 {
        title.push('…');
    }
    title
}

#[cfg(test)]
mod tests {
    use super::{branch_name, number_of, title_of};

    #[test]
    fn a_branch_name_has_the_requests_first_words_and_the_runs_tail() {
        assert_eq!(
            branch_name("Add a `subtract` function, with a test (fast!)", "run_ab12cd34ef"),
            "seshat/add-a-subtract-function-with-a-cd34ef",
        );
        assert_eq!(branch_name("  ***  ", "run_1"), "seshat/change-run1");
        let long = branch_name(&"verylongword ".repeat(10), "run_zz9988");
        assert!(long.len() <= "seshat/".len() + 40 + 1 + 6, "{long}");
        assert!(!long.contains("--") && !long.ends_with('-'), "{long}");
        // Nothing but letters, digits, `-` and `/`: it is an argument to git, and a ref's name.
        assert!(
            branch_name("a b/c .. d~e^f:g?h*i[j\\k", "run_x")
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '/')
        );
    }

    #[test]
    fn a_title_is_the_first_line_cut_short() {
        assert_eq!(title_of("\n  Fix add.\nmore"), "Fix add.");
        assert_eq!(title_of(""), "Change");
        let title = title_of(&"x".repeat(100));
        assert_eq!(title.chars().count(), 73);
        assert!(title.ends_with('…'));
    }

    #[test]
    fn the_number_is_the_last_part_of_the_address() {
        assert_eq!(number_of("https://github.com/o/r/pull/12\n"), Some(12));
        assert_eq!(number_of("https://github.com/o/r/pull/x"), None);
        assert_eq!(number_of(""), None);
    }
}
