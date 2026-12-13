//! Pull requests and issues as the panel shows them (22.2). Each type holds the fields shown and no other: what GitHub
//! sends besides never passes.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::GitHubError;
use super::read::{GitHubFilter, Reading, page_number, search_words};

/// How many rows a page of a list holds.
const ROWS: &str = "30";

#[derive(Deserialize, Serialize)]
pub(super) struct Person {
    login: String,
    #[serde(default)]
    avatar_url: Option<String>,
}

#[derive(Deserialize, Serialize)]
struct Label {
    name: String,
    #[serde(default)]
    color: Option<String>,
}

/// A pull request or an issue in a list.
#[derive(Deserialize, Serialize)]
struct Row {
    number: u64,
    title: String,
    state: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    user: Option<Person>,
    created_at: String,
    updated_at: String,
    #[serde(default)]
    labels: Vec<Label>,
    #[serde(default)]
    comments: Option<u64>,
    html_url: String,
    /// Set by the list of pull requests.
    #[serde(default, skip_serializing)]
    merged_at: Option<String>,
    /// Set by the search.
    #[serde(default, skip_serializing)]
    pull_request: Option<Merged>,
}

#[derive(Deserialize)]
struct Merged {
    #[serde(default)]
    merged_at: Option<String>,
}

impl Row {
    /// The state in one word: `open`, `draft`, `closed` or `merged`.
    fn told(mut self) -> Self {
        let merged = self.merged_at.is_some() || self.pull_request.as_ref().is_some_and(|p| p.merged_at.is_some());
        if merged {
            "merged".clone_into(&mut self.state);
        } else if self.draft && self.state == "open" {
            "draft".clone_into(&mut self.state);
        }
        self
    }
}

#[derive(Deserialize)]
struct Found {
    #[serde(default)]
    total_count: u64,
    items: Vec<Row>,
}

#[derive(Deserialize, Serialize)]
struct Branch {
    #[serde(rename = "ref")]
    name: String,
    sha: String,
    #[serde(default)]
    label: Option<String>,
}

#[derive(Deserialize, Serialize)]
struct PullRequest {
    number: u64,
    title: String,
    #[serde(default)]
    body: Option<String>,
    state: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    merged: bool,
    #[serde(default)]
    merged_at: Option<String>,
    #[serde(default)]
    mergeable_state: Option<String>,
    created_at: String,
    updated_at: String,
    #[serde(default)]
    user: Option<Person>,
    #[serde(default)]
    merged_by: Option<Person>,
    head: Branch,
    base: Branch,
    #[serde(default)]
    additions: u64,
    #[serde(default)]
    deletions: u64,
    #[serde(default)]
    changed_files: u64,
    #[serde(default)]
    commits: u64,
    #[serde(default)]
    labels: Vec<Label>,
    #[serde(default)]
    assignees: Vec<Person>,
    #[serde(default)]
    requested_reviewers: Vec<Person>,
    html_url: String,
}

#[derive(Deserialize, Serialize)]
struct Issue {
    number: u64,
    title: String,
    #[serde(default)]
    body: Option<String>,
    state: String,
    #[serde(default)]
    state_reason: Option<String>,
    created_at: String,
    updated_at: String,
    #[serde(default)]
    closed_at: Option<String>,
    #[serde(default)]
    user: Option<Person>,
    #[serde(default)]
    labels: Vec<Label>,
    #[serde(default)]
    assignees: Vec<Person>,
    html_url: String,
}

#[derive(Deserialize, Serialize)]
struct Comment {
    id: u64,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    user: Option<Person>,
    created_at: String,
    html_url: String,
}

#[derive(Deserialize, Serialize)]
struct Review {
    id: u64,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    user: Option<Person>,
    state: String,
    #[serde(default)]
    submitted_at: Option<String>,
    html_url: String,
}

/// A comment on a line of a change.
#[derive(Deserialize, Serialize)]
struct LineComment {
    id: u64,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    user: Option<Person>,
    created_at: String,
    path: String,
    #[serde(default)]
    line: Option<u64>,
    #[serde(default)]
    original_line: Option<u64>,
    #[serde(default)]
    diff_hunk: Option<String>,
    #[serde(default)]
    in_reply_to_id: Option<u64>,
    html_url: String,
}

/// A file a change touches, with its patch when GitHub gives one.
#[derive(Deserialize, Serialize)]
pub(super) struct ChangedFile {
    filename: String,
    #[serde(default)]
    previous_filename: Option<String>,
    status: String,
    #[serde(default)]
    additions: u64,
    #[serde(default)]
    deletions: u64,
    #[serde(default)]
    patch: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct ApiCommit {
    sha: String,
    commit: CommitText,
    #[serde(default)]
    author: Option<Person>,
    html_url: String,
}

#[derive(Deserialize)]
struct CommitText {
    message: String,
    #[serde(default)]
    author: Option<Signature>,
}

#[derive(Deserialize)]
struct Signature {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    date: Option<String>,
}

/// A commit in a list: its message, who wrote it and when.
#[derive(Serialize)]
pub(super) struct Commit {
    sha: String,
    message: String,
    name: Option<String>,
    date: Option<String>,
    user: Option<Person>,
    html_url: String,
}

impl From<ApiCommit> for Commit {
    fn from(api: ApiCommit) -> Self {
        let (name, date) = api
            .commit
            .author
            .map_or((None, None), |author| (author.name, author.date));
        Self {
            sha: api.sha,
            message: api.commit.message,
            name,
            date,
            user: api.author,
            html_url: api.html_url,
        }
    }
}

/// What GitHub's search is asked: the person's words, then the repository, the kind and the state.
fn question(reading: &Reading<'_>, kind: &str, state: GitHubFilter, words: Option<&str>) -> String {
    let state = match state {
        GitHubFilter::Open => " is:open",
        GitHubFilter::Closed => " is:closed",
        GitHubFilter::Merged => " is:merged",
        GitHubFilter::All => "",
    };
    let words = words.map_or_else(String::new, |words| format!("{words} "));
    let (owner, repo) = (&reading.remote.owner, &reading.remote.repo);
    format!("{words}repo:{owner}/{repo} is:{kind}{state}")
}

async fn search(reading: &Reading<'_>, question: &str, page: u32) -> Result<Value, GitHubError> {
    let page = page_number(page);
    let number = page.to_string();
    let query = [
        ("q", question),
        ("sort", "updated"),
        ("order", "desc"),
        ("per_page", ROWS),
        ("page", &number),
    ];
    let url = reading.context.url(&["search", "issues"], &query)?;
    let found: Found = reading.one(url).await?;
    let more = u64::from(page) * 30 < found.total_count;
    let items: Vec<Row> = found.items.into_iter().map(Row::told).collect();
    Ok(json!({"items": items, "more": more, "page": page, "total": found.total_count}))
}

pub(super) async fn pulls(
    reading: &Reading<'_>,
    state: GitHubFilter,
    words: Option<&str>,
    page: u32,
) -> Result<Value, GitHubError> {
    let words = search_words(words)?;
    // The list has no "merged" and no words: those are the search's.
    let listed = match state {
        GitHubFilter::Open => "open",
        GitHubFilter::Closed => "closed",
        GitHubFilter::All => "all",
        GitHubFilter::Merged => "",
    };
    if words.is_some() || listed.is_empty() {
        let question = question(reading, "pr", state, words.as_deref());
        return search(reading, &question, page).await;
    }
    let page = page_number(page);
    let number = page.to_string();
    let query = [
        ("state", listed),
        ("sort", "updated"),
        ("direction", "desc"),
        ("per_page", ROWS),
        ("page", &number),
    ];
    let (rows, more) = reading.page::<Row>(reading.url(&["pulls"], &query)?).await?;
    let items: Vec<Row> = rows.into_iter().map(Row::told).collect();
    Ok(json!({"items": items, "more": more, "page": page}))
}

pub(super) async fn pull(reading: &Reading<'_>, number: u64) -> Result<Value, GitHubError> {
    let number = number.to_string();
    let pull: PullRequest = reading.one(reading.url(&["pulls", &number], &[])?).await?;
    let comments = reading.all::<Comment>(&["issues", &number, "comments"]).await?;
    let reviews = reading.all::<Review>(&["pulls", &number, "reviews"]).await?;
    let lines = reading.all::<LineComment>(&["pulls", &number, "comments"]).await?;
    Ok(json!({
        "pull": pull,
        "truncated": comments.truncated || reviews.truncated || lines.truncated,
        "comments": comments.items,
        "reviews": reviews.items,
        "line_comments": lines.items,
    }))
}

pub(super) async fn pull_files(reading: &Reading<'_>, number: u64) -> Result<Value, GitHubError> {
    let files = reading
        .all::<ChangedFile>(&["pulls", &number.to_string(), "files"])
        .await?;
    Ok(json!({"files": files.items, "truncated": files.truncated}))
}

pub(super) async fn pull_commits(reading: &Reading<'_>, number: u64) -> Result<Value, GitHubError> {
    let page = reading
        .all::<ApiCommit>(&["pulls", &number.to_string(), "commits"])
        .await?;
    let commits: Vec<Commit> = page.items.into_iter().map(Commit::from).collect();
    Ok(json!({"commits": commits, "truncated": page.truncated}))
}

pub(super) async fn issues(
    reading: &Reading<'_>,
    state: GitHubFilter,
    words: Option<&str>,
    page: u32,
) -> Result<Value, GitHubError> {
    if state == GitHubFilter::Merged {
        return Err(GitHubError::Invalid("an issue is not merged".to_owned()));
    }
    // The list of issues holds the pull requests too: the search holds issues alone.
    let words = search_words(words)?;
    let question = question(reading, "issue", state, words.as_deref());
    search(reading, &question, page).await
}

pub(super) async fn issue(reading: &Reading<'_>, number: u64) -> Result<Value, GitHubError> {
    let number = number.to_string();
    let issue: Issue = reading.one(reading.url(&["issues", &number], &[])?).await?;
    let comments = reading.all::<Comment>(&["issues", &number, "comments"]).await?;
    Ok(json!({"issue": issue, "truncated": comments.truncated, "comments": comments.items}))
}
