//! What a run may do, handed down to the agents it starts: a child never gets a tool, a permission, a directory, time
//! or tokens its parents lack.
//!
//! A run builds its [`Authority`] when it starts and hands it to every tool call (see [`Authority::of`]). A tool that
//! starts another agent passes it to [`crate::Agent::stream_under`]; the child's run adds its own link, and each of its
//! calls is checked against the whole chain.

use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::Value;
use seshat_agent_tools::ToolContext;
use seshat_core_human::Human;
use seshat_core_types::{Error, ErrorKind};
use tokio::time::Instant;

use crate::agent::Inner;
use crate::approval::Approver;
use crate::permissions::{Decision, Policy};

/// One agent of the chain.
struct Link {
    policy: Policy,
    tools: HashSet<String>,
    /// Absolute and normalized, so a child's directory can be compared with it.
    working_dir: PathBuf,
    /// The tokens this run and the runs under it spent.
    spent: AtomicU64,
    budget: Option<u64>,
}

/// What a run may do: the policy, tools, directory and token budget of each agent above it and of its own, with the
/// deadline, the nesting room and the approver of the chain.
#[derive(Clone)]
pub struct Authority {
    /// From the top run down to this one.
    links: Vec<Arc<Link>>,
    depth: u32,
    /// How many more levels may nest under this run.
    room: u32,
    deadline: Option<Instant>,
    approver: Option<Arc<dyn Approver>>,
    human: Option<Arc<dyn Human>>,
}

impl std::fmt::Debug for Authority {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Authority")
            .field("depth", &self.depth)
            .field("room", &self.room)
            .field("working_dir", &self.working_dir())
            .finish_non_exhaustive()
    }
}

impl Authority {
    /// The authority of the run that made this tool call, if an agent run made it.
    #[must_use]
    pub fn of(ctx: &ToolContext) -> Option<&Self> {
        ctx.extension()
    }

    /// How many agents are above this run: 0 for a run started on its own.
    #[must_use]
    pub fn depth(&self) -> u32 {
        self.depth
    }

    /// The directory the run works in, absolute.
    #[must_use]
    pub fn working_dir(&self) -> &Path {
        self.links.last().map_or(Path::new("."), |link| &link.working_dir)
    }

    /// The authority of a run started on its own.
    pub(crate) fn root(inner: &Inner, started: Instant) -> Self {
        let dir = std::path::absolute(&inner.working_dir).unwrap_or_else(|_| inner.working_dir.clone());
        Self {
            links: vec![link(inner, normalize(&dir))],
            depth: 0,
            room: inner.limits.max_depth,
            deadline: inner.limits.max_duration.map(|limit| started + limit),
            approver: inner.approver.clone(),
            human: inner.human.clone(),
        }
    }

    /// The authority of a run of `inner` under this one.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::Limit`] when no more agents may nest here, [`ErrorKind::InvalidInput`] when the child's directory
    /// is outside this run's.
    pub(crate) fn child(&self, inner: &Inner, started: Instant) -> seshat_core_types::Result<Self> {
        if self.room == 0 {
            return Err(Error::new(
                ErrorKind::Limit,
                format!(
                    "no agent may start at depth {}: the nesting limit is reached",
                    self.depth + 1
                ),
            ));
        }
        let parent = self.working_dir();
        let dir = normalize(&parent.join(&inner.working_dir));
        if relative_inside(&dir, parent).is_none() {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                format!(
                    "the directory `{}` is outside the parent agent's `{}`",
                    dir.display(),
                    parent.display()
                ),
            ));
        }
        let mut links = self.links.clone();
        links.push(link(inner, dir));
        let own = inner.limits.max_duration.map(|limit| started + limit);
        Ok(Self {
            links,
            depth: self.depth + 1,
            room: (self.room - 1).min(inner.limits.max_depth),
            deadline: match (self.deadline, own) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            },
            approver: self.approver.clone(),
            human: self.human.clone(),
        })
    }

    /// The person the chain can ask: the top run's human.
    pub(crate) fn human(&self) -> Option<&Arc<dyn Human>> {
        self.human.as_ref()
    }

    /// Who answers the calls the chain asks about: the top run's approver.
    pub(crate) fn approver(&self) -> Option<&Arc<dyn Approver>> {
        self.approver.as_ref()
    }

    /// What the chain says about a call of this run: the strictest decision of every link. A tool an agent above
    /// lacks is denied, unless it `delegates`.
    pub(crate) fn decide(&self, tool: &str, input: &Value, read_only: bool, delegates: bool) -> (Decision, String) {
        let Some((own, above)) = self.links.split_last() else {
            return (Decision::Deny, "no authority".to_owned());
        };
        let mut asked: Option<(Decision, String)> = None;
        for link in above {
            if !delegates && !link.tools.contains(tool) {
                return (Decision::Deny, format!("an agent above this one has no tool `{tool}`"));
            }
            let rebased = rebase(input, &own.working_dir, &link.working_dir);
            match link.policy.decide(tool, rebased.as_ref().unwrap_or(input), read_only) {
                (Decision::Deny, reason) => return (Decision::Deny, format!("{reason}, of an agent above this one")),
                (decision @ (Decision::Ask | Decision::AskEach), reason)
                    if asked.is_none()
                        || (decision == Decision::AskEach && asked.as_ref().is_some_and(|a| a.0 == Decision::Ask)) =>
                {
                    asked = Some((decision, format!("{reason}, of an agent above this one")));
                }
                _ => {}
            }
        }
        match own.policy.decide(tool, input, read_only) {
            (Decision::Deny, reason) => (Decision::Deny, reason),
            (Decision::AskEach, reason) => (Decision::AskEach, reason),
            (Decision::Ask, reason) => match asked {
                Some((Decision::AskEach, above)) => (Decision::AskEach, above),
                Some((_, above)) => (Decision::Ask, above),
                None => (Decision::Ask, reason),
            },
            (decision, reason) => match asked {
                Some((asking, reason)) => (asking, reason),
                None => (decision, reason),
            },
        }
    }

    /// Adds `tokens` to this run's counter and to every one above it.
    pub(crate) fn spend(&self, tokens: u64) {
        for link in &self.links {
            link.spent.fetch_add(tokens, Ordering::Relaxed);
        }
    }

    /// Whether this run, or one above it, spent its token budget.
    pub(crate) fn over_budget(&self) -> bool {
        self.links.iter().any(|link| {
            link.budget
                .is_some_and(|budget| link.spent.load(Ordering::Relaxed) >= budget)
        })
    }

    /// Whether the earliest deadline of the chain passed.
    pub(crate) fn past_deadline(&self) -> bool {
        self.deadline.is_some_and(|deadline| Instant::now() >= deadline)
    }
}

fn link(inner: &Inner, working_dir: PathBuf) -> Arc<Link> {
    Arc::new(Link {
        policy: inner.policy.clone(),
        tools: inner.tools.names().map(str::to_owned).collect(),
        working_dir,
        spent: AtomicU64::new(0),
        budget: inner.limits.max_tokens,
    })
}

/// `input` with a relative `path` rewritten as seen from `ancestor`, when `dir` is under it; `None` when nothing
/// changes.
fn rebase(input: &Value, dir: &Path, ancestor: &Path) -> Option<Value> {
    let path = input.get("path")?.as_str()?;
    if Path::new(path).is_absolute() || path.starts_with(['/', '\\']) {
        return None;
    }
    let prefix = relative_inside(dir, ancestor)?;
    if prefix.as_os_str().is_empty() {
        return None;
    }
    let prefix = prefix.to_string_lossy().replace('\\', "/");
    let mut rebased = input.clone();
    rebased["path"] = Value::String(format!("{prefix}/{path}"));
    Some(rebased)
}

/// `dir` relative to `base`, when `dir` is `base` or under it.
fn relative_inside<'a>(dir: &'a Path, base: &Path) -> Option<&'a Path> {
    let rest = dir.strip_prefix(base).ok()?;
    rest.components()
        .all(|component| matches!(component, Component::Normal(_)))
        .then_some(rest)
}

/// `path` with `.` and `..` resolved as text.
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    out.pop();
                } else if !out.has_root() {
                    out.push("..");
                }
            }
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use serde_json::json;

    use super::{normalize, rebase, relative_inside};

    #[test]
    fn directories_are_compared_as_text() {
        let base = Path::new("/work/repo");
        assert_eq!(normalize(Path::new("/work/repo/./a/../b")), Path::new("/work/repo/b"));
        assert_eq!(relative_inside(Path::new("/work/repo/b"), base), Some(Path::new("b")));
        assert_eq!(relative_inside(base, base), Some(Path::new("")));
        assert_eq!(
            relative_inside(&normalize(Path::new("/work/repo/../other")), base),
            None
        );
        assert_eq!(relative_inside(Path::new("/work/repository"), base), None);
    }

    #[test]
    fn a_relative_path_is_seen_from_the_ancestor() {
        let (dir, base) = (Path::new("/work/repo/secrets"), Path::new("/work/repo"));
        assert_eq!(
            rebase(&json!({"path": "key", "x": 1}), dir, base),
            Some(json!({"path": "secrets/key", "x": 1}))
        );
        assert_eq!(rebase(&json!({"path": "/etc/passwd"}), dir, base), None);
        assert_eq!(rebase(&json!({"path": "key"}), base, base), None);
        assert_eq!(rebase(&json!({"command": "ls"}), dir, base), None);
    }
}
