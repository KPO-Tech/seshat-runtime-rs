//! The pull requests a conversation's agent opened, followed for the Changes card (22.3, `/pulls/track`): each address
//! the agent's calls printed is read, and kept when the pull request was created while that call ran.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use seshat_model_api::CancellationToken;

use super::history::{Check, checks_of, summary};
use super::read::Reading;
use super::{Context, GitHubError, GitHubRemote, remote};

/// The most addresses read at once.
const MOST: usize = 20;
/// How far GitHub's clock and this machine's may differ, in seconds.
const SKEW: u64 = 120;

/// A pull request's address that a call of the agent printed, with the time that call ran when it is known (RFC 3339,
/// UTC).
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct GitHubPullCandidate {
    /// `https://github.com/<owner>/<repository>/pull/<number>`.
    pub url: String,
    /// When the call started.
    #[serde(default)]
    pub started_at: Option<String>,
    /// When it ended.
    #[serde(default)]
    pub ended_at: Option<String>,
}

#[derive(Serialize)]
struct Tracked {
    owner: String,
    repo: String,
    number: u64,
    title: String,
    url: String,
    state: &'static str,
    additions: u64,
    deletions: u64,
    checks: &'static str,
    mergeable_state: String,
    updated_at: String,
}

#[derive(Deserialize)]
struct Pull {
    title: String,
    html_url: String,
    state: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    merged: bool,
    #[serde(default)]
    additions: u64,
    #[serde(default)]
    deletions: u64,
    #[serde(default)]
    mergeable_state: Option<String>,
    created_at: String,
    updated_at: String,
    head: Head,
}

#[derive(Deserialize)]
struct Head {
    sha: String,
}

/// The repository and number a pull request's address names.
fn named(url: &str) -> Option<(String, String, u64)> {
    let mut parts = url.strip_prefix("https://github.com/")?.split('/');
    let (owner, repo, kind, number) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    let good = kind == "pull" && parts.next().is_none() && remote::plain(owner, false) && remote::plain(repo, true);
    let number = number.parse().ok()?;
    good.then(|| (owner.to_owned(), repo.to_owned(), number))
}

/// The seconds since 1970 of a time written `YYYY-MM-DDTHH:MM:SS`, in UTC, whatever follows.
fn seconds_of(time: &str) -> Option<u64> {
    let number = |from: usize, to: usize| time.get(from..to)?.parse::<u64>().ok();
    let (year, month, day) = (number(0, 4)?, number(5, 7)?, number(8, 10)?);
    let (hour, minute, second) = (number(11, 13)?, number(14, 16)?, number(17, 19)?);
    if year < 1970 || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    // Days counted from March, so that a leap day ends its year (Howard Hinnant's `days_from_civil`).
    let year = if month <= 2 { year - 1 } else { year };
    let month = if month <= 2 { month + 9 } else { month - 3 };
    let days = year * 365 + year / 4 - year / 100 + year / 400 + (month * 153 + 2) / 5 + day - 1 - 719_468;
    Some(days * 86_400 + hour * 3_600 + minute * 60 + second)
}

/// Whether a pull request created at `created` was created by a call with this window; a call whose time is not known is
/// taken at its word.
fn opened_by(candidate: &GitHubPullCandidate, created: &str) -> bool {
    let Some(start) = candidate.started_at.as_deref().and_then(seconds_of) else {
        return true;
    };
    let end = candidate.ended_at.as_deref().and_then(seconds_of).unwrap_or(start);
    seconds_of(created).is_some_and(|at| at + SKEW >= start && at <= end + SKEW)
}

impl Context {
    pub(super) async fn track_pulls(
        &self,
        candidates: &[GitHubPullCandidate],
        cancel: &CancellationToken,
    ) -> Result<Value, GitHubError> {
        let access = match self.access(cancel).await {
            Ok(access) => access,
            Err(GitHubError::SignedOut | GitHubError::ConnectionEnded) => {
                return Ok(json!({"pulls": [], "credential": "none"}));
            }
            Err(error) => return Err(error),
        };
        let mut reading = Reading {
            context: self,
            remote: GitHubRemote {
                name: String::new(),
                owner: String::new(),
                repo: String::new(),
            },
            access,
            cancel,
        };
        let mut pulls: Vec<Tracked> = Vec::new();
        let mut note = None;
        for candidate in candidates.iter().take(MOST) {
            let Some((owner, repo, number)) = named(&candidate.url) else {
                continue;
            };
            if pulls
                .iter()
                .any(|kept| kept.owner == owner && kept.repo == repo && kept.number == number)
            {
                continue;
            }
            reading.remote.owner.clone_from(&owner);
            reading.remote.repo.clone_from(&repo);
            let url = reading.url(&["pulls", &number.to_string()], &[])?;
            let pull: Pull = match reading.one(url).await {
                Ok(pull) => pull,
                // One this account cannot see hides no other.
                Err(error @ (GitHubError::NotFound(_) | GitHubError::Forbidden(_))) => {
                    note = Some(error.to_string());
                    continue;
                }
                Err(error) => return Err(error),
            };
            if !opened_by(candidate, &pull.created_at) {
                continue;
            }
            let state = if pull.merged {
                "merged"
            } else if pull.state != "open" {
                "closed"
            } else if pull.draft {
                "draft"
            } else {
                "open"
            };
            // The checks of a pull request that is over are not asked again.
            let checks = if matches!(state, "open" | "draft") {
                let (checks, unread) = checks_of(&reading, &pull.head.sha).await?;
                let states: Vec<_> = checks.iter().map(Check::state).collect();
                summary(&states, unread.iter().any(|part| *part != "check_runs"))
            } else {
                "none"
            };
            pulls.push(Tracked {
                owner,
                repo,
                number,
                title: pull.title,
                url: pull.html_url,
                state,
                additions: pull.additions,
                deletions: pull.deletions,
                checks,
                mergeable_state: pull.mergeable_state.unwrap_or_else(|| "unknown".to_owned()),
                updated_at: pull.updated_at,
            });
        }
        Ok(json!({"pulls": pulls, "credential": "connector", "note": note}))
    }
}

#[cfg(test)]
mod tests {
    use super::{GitHubPullCandidate, named, opened_by, seconds_of};

    #[test]
    fn only_the_address_of_a_pull_request_is_taken() {
        assert_eq!(
            named("https://github.com/o/r.x/pull/12"),
            Some(("o".to_owned(), "r.x".to_owned(), 12))
        );
        for bad in [
            "http://github.com/o/r/pull/1",
            "https://github.com.evil/o/r/pull/1",
            "https://github.com/o/r/issues/1",
            "https://github.com/o/r/pull/1/files",
            "https://github.com/o/../pull/1",
            "https://github.com/o/r/pull/x",
        ] {
            assert_eq!(named(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_time_is_read_as_seconds() {
        assert_eq!(seconds_of("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(seconds_of("2026-11-30T12:34:56.789Z"), Some(1_796_042_096));
        assert_eq!(seconds_of("2024-03-01T00:00:00Z"), Some(1_709_251_200));
        assert_eq!(seconds_of("yesterday"), None);
        assert_eq!(seconds_of("2026-13-01T00:00:00Z"), None);
    }

    #[test]
    fn a_pull_request_is_the_calls_when_it_was_created_while_it_ran() {
        let call = GitHubPullCandidate {
            url: String::new(),
            started_at: Some("2026-11-30T12:00:00.000Z".to_owned()),
            ended_at: Some("2026-11-30T12:00:10.000Z".to_owned()),
        };
        assert!(opened_by(&call, "2026-11-30T12:00:05Z"));
        assert!(opened_by(&call, "2026-11-30T11:58:30Z"), "clocks differ");
        assert!(!opened_by(&call, "2026-11-30T11:50:00Z"), "there before the call");
        assert!(!opened_by(&call, "2026-11-30T12:10:00Z"));
        assert!(opened_by(&GitHubPullCandidate::default(), "2020-01-01T00:00:00Z"));
    }
}
