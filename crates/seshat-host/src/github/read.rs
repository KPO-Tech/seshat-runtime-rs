//! What the panel reads of a project's repository (22.2): one question, one answer built from the fields it shows.
//!
//! Nothing a page gives is pasted into an address: a path and a ref are checked, then given to the URL type as segments
//! or query values.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use seshat_model_api::CancellationToken;

use super::account::Access;
use super::client::TOO_BIG;
use super::{Context, GitHubError, GitHubRemote, history, lines, repository, threads};
use crate::store::platform::Projects;

/// The most of a file shown.
const FILE_BYTES: usize = 1024 * 1024;
/// The longest path, ref and search taken.
const PATH_CHARS: usize = 1024;
const REF_CHARS: usize = 255;
const SEARCH_CHARS: usize = 256;
/// The furthest page of a list asked for.
const LAST_PAGE: u32 = 100;
/// Asks GitHub for a file's own bytes.
const RAW: &str = "application/vnd.github.raw+json";

/// Which pull requests or issues a list holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum GitHubFilter {
    /// The open ones.
    #[default]
    Open,
    /// The closed ones, merged or not.
    Closed,
    /// The merged pull requests.
    Merged,
    /// All of them.
    All,
}

fn first_page() -> u32 {
    1
}

/// A question about the GitHub repository of a project. A ref is a branch, a tag or a commit; without one, the
/// repository's default branch answers.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(tag = "what", rename_all = "snake_case")]
#[non_exhaustive]
pub enum GitHubRead {
    /// What one folder holds; the root for an empty path.
    Tree {
        /// The folder, from the root.
        #[serde(default)]
        path: String,
        /// The ref read.
        #[serde(default)]
        at: Option<String>,
    },
    /// A file's text, when it is text and not too big.
    File {
        /// The file, from the root.
        path: String,
        /// The ref read.
        #[serde(default)]
        at: Option<String>,
    },
    /// The path of every file, for a search by name.
    Paths {
        /// The ref read.
        at: String,
    },
    /// A page of the pull requests.
    Pulls {
        /// Which ones.
        #[serde(default)]
        state: GitHubFilter,
        /// Words and qualifiers of GitHub's search, within this repository.
        #[serde(default)]
        search: Option<String>,
        /// The page, from 1.
        #[serde(default = "first_page")]
        page: u32,
    },
    /// One pull request with its comments, reviews and the comments on its lines.
    Pull {
        /// Its number.
        number: u64,
    },
    /// The files a pull request changes.
    PullFiles {
        /// Its number.
        number: u64,
    },
    /// The commits of a pull request.
    PullCommits {
        /// Its number.
        number: u64,
    },
    /// A page of the issues.
    Issues {
        /// Which ones.
        #[serde(default)]
        state: GitHubFilter,
        /// Words and qualifiers of GitHub's search, within this repository.
        #[serde(default)]
        search: Option<String>,
        /// The page, from 1.
        #[serde(default = "first_page")]
        page: u32,
    },
    /// One issue with its comments.
    Issue {
        /// Its number.
        number: u64,
    },
    /// The checks of a pull request's last commit.
    PullChecks {
        /// Its number.
        number: u64,
    },
    /// A page of the commits of a ref, those that touch a path when one is given.
    Commits {
        /// The ref read.
        at: String,
        /// The file or folder.
        #[serde(default)]
        path: Option<String>,
        /// The page, from 1.
        #[serde(default = "first_page")]
        page: u32,
    },
    /// One commit with the files it changes.
    Commit {
        /// Its identifier.
        sha: String,
    },
    /// What a ref holds that another does not.
    Compare {
        /// The ref compared with.
        base: String,
        /// The ref compared.
        head: String,
    },
    /// A page of the workflow runs.
    Runs {
        /// Those of one branch only.
        #[serde(default)]
        branch: Option<String>,
        /// The page, from 1.
        #[serde(default = "first_page")]
        page: u32,
    },
    /// The jobs of a workflow run, with their steps.
    Jobs {
        /// The run's identifier.
        run: u64,
    },
    /// The end of a job's log.
    JobLog {
        /// The job's identifier.
        job: u64,
    },
    /// What GitHub says of a job beside its log.
    JobNotes {
        /// The job's identifier.
        job: u64,
    },
    /// The lines of code of a ref, counted by language.
    Lines {
        /// The ref counted.
        at: String,
    },
    /// A page of the releases.
    Releases {
        /// The page, from 1.
        #[serde(default = "first_page")]
        page: u32,
    },
}

/// The segments of a path from the repository's root; none for the root itself.
pub(super) fn segments(path: &str) -> Result<Vec<&str>, GitHubError> {
    if path.is_empty() {
        return Ok(Vec::new());
    }
    let bad = |part: &str| {
        part.is_empty() || part == "." || part == ".." || part.contains('\\') || part.chars().any(char::is_control)
    };
    let parts: Vec<&str> = path.split('/').collect();
    if path.chars().count() > PATH_CHARS || parts.iter().any(|part| bad(part)) {
        return Err(GitHubError::Invalid("this is not a path of the repository".to_owned()));
    }
    Ok(parts)
}

/// A ref as git could name one: no space, no control character, no `..`.
pub(super) fn reference(at: &str) -> Result<&str, GitHubError> {
    let bad = at.is_empty()
        || at.chars().count() > REF_CHARS
        || at.contains("..")
        || at.chars().any(|c| c.is_control() || c.is_whitespace());
    if bad {
        return Err(GitHubError::Invalid(
            "this is not a branch, a tag or a commit".to_owned(),
        ));
    }
    Ok(at)
}

/// The person's search, kept within the repository: GitHub would add another repository to the one asked.
pub(super) fn search_words(search: Option<&str>) -> Result<Option<String>, GitHubError> {
    let words: String = search
        .unwrap_or_default()
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let words = words.trim();
    if words.is_empty() {
        return Ok(None);
    }
    if words.chars().count() > SEARCH_CHARS {
        return Err(GitHubError::Invalid("the search is too long".to_owned()));
    }
    let widens = words.split_whitespace().any(|word| {
        let word = word.trim_start_matches(['-', '(', '"']).to_ascii_lowercase();
        ["repo:", "org:", "user:"].iter().any(|q| word.starts_with(q))
    });
    if widens {
        return Err(GitHubError::Invalid(
            "the search is within this repository: remove `repo:`, `org:` and `user:`".to_owned(),
        ));
    }
    Ok(Some(words.to_owned()))
}

pub(super) fn page_number(page: u32) -> u32 {
    page.clamp(1, LAST_PAGE)
}

/// A repository being read: where it is, and with what.
pub(super) struct Reading<'a> {
    pub(super) context: &'a Context,
    pub(super) remote: GitHubRemote,
    pub(super) access: Access,
    pub(super) cancel: &'a CancellationToken,
}

impl Reading<'_> {
    /// The address of `rest` under the repository, with `query`.
    pub(super) fn url(&self, rest: &[&str], query: &[(&str, &str)]) -> Result<reqwest::Url, GitHubError> {
        let mut parts = vec!["repos", self.remote.owner.as_str(), self.remote.repo.as_str()];
        parts.extend_from_slice(rest);
        self.context.url(&parts, query)
    }

    /// One value of the API.
    pub(super) async fn one<T: serde::de::DeserializeOwned>(&self, url: reqwest::Url) -> Result<T, GitHubError> {
        let (token, generation) = (&self.access.token, self.access.generation);
        self.context.read_json(token, url, generation, self.cancel).await
    }

    /// One page of a list, and whether another follows.
    pub(super) async fn page<T: serde::de::DeserializeOwned>(
        &self,
        url: reqwest::Url,
    ) -> Result<(Vec<T>, bool), GitHubError> {
        let (token, generation) = (&self.access.token, self.access.generation);
        self.context.read_page(token, url, generation, self.cancel).await
    }

    /// Every page of a list, up to the most one list may have.
    pub(super) async fn all<T: serde::de::DeserializeOwned>(
        &self,
        rest: &[&str],
    ) -> Result<super::GitHubPage<T>, GitHubError> {
        let url = self.url(rest, &[("per_page", "100")])?;
        let (token, generation) = (&self.access.token, self.access.generation);
        self.context.follow_from(token, url, generation, self.cancel).await
    }

    async fn tree(&self, path: &str, at: Option<&str>) -> Result<Value, GitHubError> {
        let mut rest = vec!["contents"];
        rest.extend(segments(path)?);
        let at = at.map(reference).transpose()?;
        let query: Vec<(&str, &str)> = at.map(|at| ("ref", at)).into_iter().collect();
        let listed: Value = self.one(self.url(&rest, &query)?).await?;
        let mut entries: Vec<Entry> = serde_json::from_value(listed)
            .map_err(|_| GitHubError::Invalid("this is not a folder of the repository".to_owned()))?;
        // Folders first, then by name.
        entries.sort_by_key(|entry| (entry.kind != "dir", entry.name.to_lowercase()));
        Ok(json!({"path": path, "entries": entries}))
    }

    async fn file(&self, path: &str, at: Option<&str>) -> Result<Value, GitHubError> {
        let parts = segments(path)?;
        if parts.is_empty() {
            return Err(GitHubError::Invalid("no file is named".to_owned()));
        }
        let mut rest = vec!["contents"];
        rest.extend(parts);
        let at = at.map(reference).transpose()?;
        let query: Vec<(&str, &str)> = at.map(|at| ("ref", at)).into_iter().collect();
        let url = self.url(&rest, &query)?;
        let (token, generation) = (&self.access.token, self.access.generation);
        let read = self
            .context
            .get_as(token, url, RAW, Some(generation), self.cancel)
            .await;
        let body = match read {
            Ok(fetched) => fetched.body(),
            Err(GitHubError::Unexpected { message, .. }) if message == TOO_BIG => {
                return Ok(json!({"path": path, "too_big": true}));
            }
            Err(error) => return Err(error),
        };
        let size = body.len();
        if size > FILE_BYTES {
            return Ok(json!({"path": path, "size": size, "too_big": true}));
        }
        Ok(match std::str::from_utf8(&body) {
            Ok(text) if !text.contains('\0') => json!({"path": path, "size": size, "text": text}),
            _ => json!({"path": path, "size": size, "binary": true}),
        })
    }

    async fn paths(&self, at: &str) -> Result<Value, GitHubError> {
        let url = self.url(&["git", "trees", reference(at)?], &[("recursive", "1")])?;
        let tree: Tree = self.one(url).await?;
        let paths: Vec<String> = tree
            .tree
            .into_iter()
            .filter(|item| item.kind == "blob")
            .map(|item| item.path)
            .collect();
        Ok(json!({"paths": paths, "truncated": tree.truncated}))
    }
}

#[derive(Deserialize, Serialize)]
struct Entry {
    name: String,
    path: String,
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    size: u64,
    sha: String,
}

#[derive(Deserialize)]
struct Tree {
    tree: Vec<TreeItem>,
    #[serde(default)]
    truncated: bool,
}

#[derive(Deserialize)]
struct TreeItem {
    path: String,
    #[serde(rename = "type")]
    kind: String,
}

impl Context {
    pub(super) async fn read(
        &self,
        projects: &dyn Projects,
        project: &str,
        what: &GitHubRead,
        cancel: &CancellationToken,
    ) -> Result<Value, GitHubError> {
        let (remote, _) = repository::find(repository::folder(projects, project)?)
            .await
            .map_err(|(problem, _)| GitHubError::NoRepository(problem.message))?;
        let access = self.access(cancel).await?;
        let reading = Reading {
            context: self,
            remote,
            access,
            cancel,
        };
        match what {
            GitHubRead::Tree { path, at } => reading.tree(path, at.as_deref()).await,
            GitHubRead::File { path, at } => reading.file(path, at.as_deref()).await,
            GitHubRead::Paths { at } => reading.paths(at).await,
            GitHubRead::Pulls { state, search, page } => {
                threads::pulls(&reading, *state, search.as_deref(), *page).await
            }
            GitHubRead::Pull { number } => threads::pull(&reading, *number).await,
            GitHubRead::PullFiles { number } => threads::pull_files(&reading, *number).await,
            GitHubRead::PullCommits { number } => threads::pull_commits(&reading, *number).await,
            GitHubRead::Issues { state, search, page } => {
                threads::issues(&reading, *state, search.as_deref(), *page).await
            }
            GitHubRead::Issue { number } => threads::issue(&reading, *number).await,
            GitHubRead::PullChecks { number } => history::pull_checks(&reading, *number).await,
            GitHubRead::Commits { at, path, page } => history::commits(&reading, at, path.as_deref(), *page).await,
            GitHubRead::Commit { sha } => history::commit(&reading, sha).await,
            GitHubRead::Compare { base, head } => history::compare(&reading, base, head).await,
            GitHubRead::Runs { branch, page } => history::runs(&reading, branch.as_deref(), *page).await,
            GitHubRead::Jobs { run } => history::jobs(&reading, *run).await,
            GitHubRead::JobLog { job } => history::job_log(&reading, *job).await,
            GitHubRead::JobNotes { job } => history::job_notes(&reading, *job).await,
            GitHubRead::Lines { at } => lines::lines(&reading, at).await,
            GitHubRead::Releases { page } => history::releases(&reading, *page).await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{page_number, reference, search_words, segments};

    #[test]
    fn a_path_stays_in_the_repository() {
        assert_eq!(segments("").unwrap(), Vec::<&str>::new());
        assert_eq!(segments("src/a b/é.rs").unwrap(), ["src", "a b", "é.rs"]);
        for bad in ["/etc", "a/", "a//b", "..", "a/../b", "a/./b", "a\\b", "a\nb"] {
            assert!(segments(bad).is_err(), "{bad:?}");
        }
        assert!(segments(&"a/".repeat(600)).is_err());
    }

    #[test]
    fn a_ref_is_one_git_could_name() {
        for good in ["main", "feature/x", "v1.0", "0123abc"] {
            assert_eq!(reference(good).unwrap(), good);
        }
        for bad in ["", "a b", "a..b", "a\tb", &"x".repeat(256)] {
            assert!(reference(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_search_stays_within_the_repository() {
        assert_eq!(search_words(None).unwrap(), None);
        assert_eq!(search_words(Some("  ")).unwrap(), None);
        assert_eq!(
            search_words(Some(" label:bug\nauthor:o ")).unwrap().as_deref(),
            Some("label:bug author:o")
        );
        for bad in ["repo:a/b", "x ORG:a", "-user:me", "(repo:a/b"] {
            assert!(search_words(Some(bad)).is_err(), "{bad:?}");
        }
        assert!(search_words(Some(&"x".repeat(257))).is_err());
        assert_eq!((page_number(0), page_number(7), page_number(1_000)), (1, 7, 100));
    }
}
