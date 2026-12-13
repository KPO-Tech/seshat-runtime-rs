//! The history, the CI and the releases of a repository as the panel shows them (22.3). Each type holds the fields shown
//! and no other.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::GitHubError;
use super::client::REQUEST;
use super::read::{Reading, page_number, reference};
use super::threads::{ApiCommit, ChangedFile, Commit, Person};

/// The end of a job's log that is shown.
const LOG_BYTES: usize = 256 * 1024;
/// The most lines marked as errors listed.
const ERRORS: usize = 50;
/// The most characters of one annotation shown.
const NOTE_CHARS: usize = 1_000;
/// The most files GitHub gives for one commit or comparison.
const FILES: usize = 300;

/// Where one check stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Outcome {
    Passing,
    Failing,
    Pending,
    Neutral,
}

/// A check run or a workflow run, from its status and its conclusion.
pub(super) fn outcome(status: &str, conclusion: Option<&str>) -> Outcome {
    if status != "completed" {
        return Outcome::Pending;
    }
    match conclusion {
        Some("success") => Outcome::Passing,
        Some("failure" | "timed_out" | "cancelled" | "action_required" | "startup_failure") => Outcome::Failing,
        _ => Outcome::Neutral,
    }
}

/// A commit status, the older kind of check.
fn status_outcome(state: &str) -> Outcome {
    match state {
        "success" => Outcome::Passing,
        "failure" | "error" => Outcome::Failing,
        _ => Outcome::Pending,
    }
}

/// All of the checks in one word: `failing` beats `pending` beats `passing`; `none` when there is none, `unknown` when
/// some could not be read and the others say nothing wrong.
pub(super) fn summary(checks: &[Outcome], unread: bool) -> &'static str {
    if checks.contains(&Outcome::Failing) {
        "failing"
    } else if checks.contains(&Outcome::Pending) {
        "pending"
    } else if unread {
        "unknown"
    } else if checks.contains(&Outcome::Passing) {
        "passing"
    } else {
        "none"
    }
}

#[derive(Serialize)]
pub(super) struct Check {
    name: String,
    state: Outcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    url: Option<String>,
    /// The workflow run to read the jobs of.
    #[serde(skip_serializing_if = "Option::is_none")]
    run: Option<u64>,
    /// The job of that run the check is, when it is one.
    #[serde(skip_serializing_if = "Option::is_none")]
    job: Option<u64>,
}

/// The run and the job a check of GitHub Actions is, read in the address of its page:
/// `.../actions/runs/<run>/job/<job>`. Both are then asked of this repository alone.
fn run_and_job(page: &str) -> Option<(u64, u64)> {
    let (_, after) = page.split_once("/actions/runs/")?;
    let (run, job) = after.split_once("/job/")?;
    let job = job.split(['/', '?', '#']).next()?;
    Some((run.parse().ok()?, job.parse().ok()?))
}

impl Check {
    pub(super) fn state(&self) -> Outcome {
        self.state
    }
}

#[derive(Deserialize)]
struct Statuses {
    statuses: Vec<Status>,
}

#[derive(Deserialize)]
struct Status {
    context: String,
    state: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    target_url: Option<String>,
}

#[derive(Deserialize)]
struct CheckRuns {
    check_runs: Vec<CheckRun>,
}

#[derive(Deserialize)]
struct CheckRun {
    name: String,
    status: String,
    #[serde(default)]
    conclusion: Option<String>,
    #[serde(default)]
    html_url: Option<String>,
}

#[derive(Deserialize)]
struct Runs {
    #[serde(default)]
    total_count: u64,
    workflow_runs: Vec<Run>,
}

// The names are GitHub's, which the page is given as they are.
#[allow(clippy::struct_field_names)]
#[derive(Deserialize, Serialize)]
struct Run {
    id: u64,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    display_title: Option<String>,
    status: String,
    #[serde(default)]
    conclusion: Option<String>,
    #[serde(default)]
    head_branch: Option<String>,
    head_sha: String,
    event: String,
    run_number: u64,
    created_at: String,
    updated_at: String,
    html_url: String,
    #[serde(default)]
    actor: Option<Person>,
}

/// A part GitHub may refuse to this token: `None` then, and said.
fn allowed<T>(read: Result<T, GitHubError>) -> Result<Option<T>, GitHubError> {
    match read {
        Ok(value) => Ok(Some(value)),
        Err(GitHubError::Forbidden(_) | GitHubError::NotFound(_)) => Ok(None),
        Err(error) => Err(error),
    }
}

/// The checks of the commit `sha`: its statuses, then its check runs, or its workflow runs when this token may not read
/// the former. The names of what could not be read come with them.
pub(super) async fn checks_of(
    reading: &Reading<'_>,
    sha: &str,
) -> Result<(Vec<Check>, Vec<&'static str>), GitHubError> {
    let sha = reference(sha)?;
    let mut checks = Vec::new();
    let mut unread = Vec::new();
    let url = reading.url(&["commits", sha, "status"], &[("per_page", "100")])?;
    match allowed(reading.one::<Statuses>(url).await)? {
        Some(read) => checks.extend(read.statuses.into_iter().map(|status| Check {
            state: status_outcome(&status.state),
            name: status.context,
            detail: status.description,
            url: status.target_url,
            run: None,
            job: None,
        })),
        None => unread.push("statuses"),
    }
    let url = reading.url(&["commits", sha, "check-runs"], &[("per_page", "100")])?;
    if let Some(read) = allowed(reading.one::<CheckRuns>(url).await)? {
        checks.extend(read.check_runs.into_iter().map(|run| {
            let ids = run.html_url.as_deref().and_then(run_and_job);
            Check {
                state: outcome(&run.status, run.conclusion.as_deref()),
                name: run.name,
                detail: run.conclusion,
                url: run.html_url,
                run: ids.map(|(run, _)| run),
                job: ids.map(|(_, job)| job),
            }
        }));
    } else {
        unread.push("check_runs");
        let url = reading.url(&["actions", "runs"], &[("head_sha", sha), ("per_page", "50")])?;
        match allowed(reading.one::<Runs>(url).await)? {
            Some(read) => checks.extend(read.workflow_runs.into_iter().map(|run| Check {
                state: outcome(&run.status, run.conclusion.as_deref()),
                name: run.name.unwrap_or_else(|| run.event.clone()),
                detail: run.conclusion,
                url: Some(run.html_url),
                run: Some(run.id),
                job: None,
            })),
            None => unread.push("workflow_runs"),
        }
    }
    Ok((checks, unread))
}

#[derive(Deserialize)]
struct Head {
    head: Sha,
}

#[derive(Deserialize)]
struct Sha {
    sha: String,
}

pub(super) async fn pull_checks(reading: &Reading<'_>, number: u64) -> Result<Value, GitHubError> {
    let pull: Head = reading.one(reading.url(&["pulls", &number.to_string()], &[])?).await?;
    let (checks, unread) = checks_of(reading, &pull.head.sha).await?;
    let states: Vec<Outcome> = checks.iter().map(|check| check.state).collect();
    // Workflow runs stand in for check runs: only another app's check may then be missing, which is said apart.
    let missing = unread.iter().any(|part| *part != "check_runs");
    Ok(json!({
        "summary": summary(&states, missing),
        "checks": checks,
        "unread": unread,
        "sha": pull.head.sha,
    }))
}

pub(super) async fn commits(
    reading: &Reading<'_>,
    at: &str,
    path: Option<&str>,
    page: u32,
) -> Result<Value, GitHubError> {
    let page = page_number(page);
    let number = page.to_string();
    let mut query = vec![("sha", reference(at)?), ("per_page", "40"), ("page", number.as_str())];
    let path = path.filter(|path| !path.is_empty());
    if let Some(path) = path {
        super::read::segments(path)?;
        query.push(("path", path));
    }
    let (rows, more) = reading.page::<ApiCommit>(reading.url(&["commits"], &query)?).await?;
    let commits: Vec<Commit> = rows.into_iter().map(Commit::from).collect();
    Ok(json!({"commits": commits, "more": more, "page": page}))
}

#[derive(Deserialize)]
struct OneCommit {
    #[serde(flatten)]
    commit: ApiCommit,
    #[serde(default)]
    stats: Stats,
    #[serde(default)]
    files: Vec<ChangedFile>,
}

#[derive(Default, Deserialize, Serialize)]
struct Stats {
    #[serde(default)]
    additions: u64,
    #[serde(default)]
    deletions: u64,
}

pub(super) async fn commit(reading: &Reading<'_>, sha: &str) -> Result<Value, GitHubError> {
    let read: OneCommit = reading.one(reading.url(&["commits", reference(sha)?], &[])?).await?;
    Ok(json!({
        "commit": Commit::from(read.commit),
        "stats": read.stats,
        "truncated": read.files.len() >= FILES,
        "files": read.files,
    }))
}

#[derive(Deserialize)]
struct Comparison {
    status: String,
    #[serde(default)]
    ahead_by: u64,
    #[serde(default)]
    behind_by: u64,
    #[serde(default)]
    total_commits: u64,
    #[serde(default)]
    commits: Vec<ApiCommit>,
    #[serde(default)]
    files: Vec<ChangedFile>,
    html_url: String,
}

pub(super) async fn compare(reading: &Reading<'_>, base: &str, head: &str) -> Result<Value, GitHubError> {
    let range = format!("{}...{}", reference(base)?, reference(head)?);
    let url = reading.url(&["compare", &range], &[("per_page", "100")])?;
    let read: Comparison = reading.one(url).await?;
    let truncated = read.files.len() >= FILES || read.total_commits > read.commits.len() as u64;
    let commits: Vec<Commit> = read.commits.into_iter().map(Commit::from).collect();
    Ok(json!({
        "status": read.status,
        "ahead_by": read.ahead_by,
        "behind_by": read.behind_by,
        "commits": commits,
        "files": read.files,
        "truncated": truncated,
        "html_url": read.html_url,
    }))
}

pub(super) async fn runs(reading: &Reading<'_>, branch: Option<&str>, page: u32) -> Result<Value, GitHubError> {
    let page = page_number(page);
    let number = page.to_string();
    let mut query = vec![("per_page", "30"), ("page", number.as_str())];
    if let Some(branch) = branch.filter(|branch| !branch.is_empty()) {
        query.push(("branch", reference(branch)?));
    }
    let read: Runs = reading.one(reading.url(&["actions", "runs"], &query)?).await?;
    let more = u64::from(page) * 30 < read.total_count;
    Ok(json!({"items": read.workflow_runs, "more": more, "page": page}))
}

#[derive(Deserialize)]
struct Jobs {
    #[serde(default)]
    total_count: u64,
    jobs: Vec<Job>,
}

#[derive(Deserialize, Serialize)]
struct Job {
    id: u64,
    name: String,
    status: String,
    #[serde(default)]
    conclusion: Option<String>,
    #[serde(default)]
    started_at: Option<String>,
    #[serde(default)]
    completed_at: Option<String>,
    html_url: String,
    #[serde(default)]
    steps: Vec<Step>,
}

#[derive(Deserialize, Serialize)]
struct Step {
    number: u64,
    name: String,
    status: String,
    #[serde(default)]
    conclusion: Option<String>,
}

pub(super) async fn jobs(reading: &Reading<'_>, run: u64) -> Result<Value, GitHubError> {
    let url = reading.url(&["actions", "runs", &run.to_string(), "jobs"], &[("per_page", "100")])?;
    let read: Jobs = reading.one(url).await?;
    let truncated = read.total_count > read.jobs.len() as u64;
    Ok(json!({"jobs": read.jobs, "truncated": truncated}))
}

/// What GitHub says of a job beside its log: why it did not start, for one.
#[derive(Deserialize, Serialize)]
struct Note {
    #[serde(default, rename(deserialize = "annotation_level"))]
    level: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    message: Option<String>,
}

/// The annotations of a job, whose check run has the job's own identifier. `unread` when the account may not read them.
pub(super) async fn job_notes(reading: &Reading<'_>, job: u64) -> Result<Value, GitHubError> {
    let url = reading.url(&["check-runs", &job.to_string(), "annotations"], &[("per_page", "20")])?;
    let mut notes = match reading.page::<Note>(url).await {
        Ok((notes, _)) => notes,
        Err(GitHubError::Forbidden(_) | GitHubError::NotFound(_)) => {
            return Ok(json!({"notes": [], "unread": true}));
        }
        Err(error) => return Err(error),
    };
    for note in &mut notes {
        if let Some(message) = &mut note.message {
            *message = message.chars().take(NOTE_CHARS).collect();
        }
    }
    Ok(json!({"notes": notes, "unread": false}))
}

/// A line of a log without the time GitHub puts before it, nor the colour codes of a terminal.
fn plain_line(line: &str) -> String {
    let line = line.trim_start_matches('\u{feff}').trim_end_matches('\r');
    let stamped = line
        .split_once(' ')
        .filter(|(time, _)| time.len() >= 20 && time.ends_with('Z') && time.as_bytes().get(10) == Some(&b'T'));
    let line = stamped.map_or(line, |(_, rest)| rest);
    let mut plain = String::with_capacity(line.len());
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            // An escape sequence ends at its first letter.
            for next in chars.by_ref() {
                if next.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            plain.push(c);
        }
    }
    plain
}

pub(super) async fn job_log(reading: &Reading<'_>, job: u64) -> Result<Value, GitHubError> {
    let url = reading.url(&["actions", "jobs", &job.to_string(), "logs"], &[])?;
    let (token, generation) = (&reading.access.token, reading.access.generation);
    let (bytes, truncated) = reading
        .context
        .download_tail(token, url, LOG_BYTES, REQUEST, generation, reading.cancel)
        .await?;
    let text = String::from_utf8_lossy(&bytes);
    // A cut log starts in the middle of a line: that piece is left out.
    let text = match (truncated, text.split_once('\n')) {
        (true, Some((_, whole))) => whole,
        _ => &text,
    };
    let lines: Vec<String> = text.lines().map(plain_line).collect();
    let errors: Vec<&str> = lines
        .iter()
        .filter_map(|line| line.split_once("##[error]").map(|(_, said)| said))
        .take(ERRORS)
        .collect();
    Ok(json!({"text": lines.join("\n"), "errors": errors, "truncated": truncated}))
}

#[derive(Deserialize, Serialize)]
struct Release {
    id: u64,
    #[serde(default)]
    name: Option<String>,
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    created_at: String,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    author: Option<Person>,
    #[serde(default)]
    body: Option<String>,
    html_url: String,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Deserialize, Serialize)]
struct Asset {
    name: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    download_count: u64,
    browser_download_url: String,
}

pub(super) async fn releases(reading: &Reading<'_>, page: u32) -> Result<Value, GitHubError> {
    let page = page_number(page);
    let number = page.to_string();
    let url = reading.url(&["releases"], &[("per_page", "20"), ("page", &number)])?;
    let (items, more) = reading.page::<Release>(url).await?;
    Ok(json!({"items": items, "more": more, "page": page}))
}

#[cfg(test)]
mod tests {
    use super::{Outcome, outcome, plain_line, run_and_job, summary};

    #[test]
    fn a_check_is_told_by_its_status_and_conclusion() {
        assert_eq!(outcome("in_progress", None), Outcome::Pending);
        assert_eq!(outcome("queued", Some("success")), Outcome::Pending);
        assert_eq!(outcome("completed", Some("success")), Outcome::Passing);
        for failed in [
            "failure",
            "timed_out",
            "cancelled",
            "action_required",
            "startup_failure",
        ] {
            assert_eq!(outcome("completed", Some(failed)), Outcome::Failing, "{failed}");
        }
        assert_eq!(outcome("completed", Some("skipped")), Outcome::Neutral);
        assert_eq!(outcome("completed", None), Outcome::Neutral);
    }

    #[test]
    fn the_worst_check_names_them_all() {
        use Outcome::{Failing, Neutral, Passing, Pending};
        assert_eq!(summary(&[Passing, Pending, Failing], false), "failing");
        assert_eq!(summary(&[Passing, Pending], true), "pending");
        assert_eq!(summary(&[Passing], true), "unknown");
        assert_eq!(summary(&[Passing, Neutral], false), "passing");
        assert_eq!(summary(&[Neutral], false), "none");
        assert_eq!(summary(&[], false), "none");
    }

    #[test]
    fn a_check_of_actions_is_a_job_of_a_run() {
        let page = "https://github.com/o/r/actions/runs/12/job/34";
        assert_eq!(run_and_job(page), Some((12, 34)));
        assert_eq!(run_and_job(&format!("{page}?pr=7")), Some((12, 34)));
        for other in [
            "https://github.com/o/r/runs/34",
            "https://github.com/o/r/actions/runs/12",
            "https://github.com/o/r/actions/runs/x/job/34",
            "https://github.com/o/r/actions/runs/12/job/",
            "https://ci.example/build/5",
        ] {
            assert_eq!(run_and_job(other), None, "{other}");
        }
    }

    #[test]
    fn a_log_line_loses_its_time_and_colours() {
        assert_eq!(
            plain_line("\u{feff}2026-11-30T12:00:00.1234567Z \u{1b}[31m##[error]no\u{1b}[0m\r"),
            "##[error]no"
        );
        assert_eq!(plain_line("a line of its own"), "a line of its own");
    }
}
