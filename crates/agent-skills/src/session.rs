//! Skills in one conversation: the tool that starts them, and the approver that lets their allowed tools run.

use std::fmt::Write as _;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde_json::{Value, json};
use seshat_agent_loop::approval::{Approval, ApprovalFuture, ApprovalRequest, Approver};
use seshat_agent_loop::permissions::{Decision, Mode, Policy};
use seshat_agent_tools::{Tool, ToolContext, ToolFuture, ToolOutput};
use seshat_core_types::ToolSpec;

use crate::set::{Problem, SKILL_FILE, Skill, SkillSet};

/// The name of the tool that starts a skill.
pub const SKILL_TOOL: &str = "skill";

/// The most files listed beside a started skill.
const MAX_FILES: usize = 50;

/// The skills of one conversation: which are started, and what their allowed tools let run. Cheap to clone; clones
/// share the started skills.
#[derive(Clone, Debug)]
pub struct SkillSession {
    set: Arc<SkillSet>,
    /// The started skills, with the policy their `allowed-tools` make.
    active: Arc<Mutex<Vec<(String, Policy)>>>,
}

impl SkillSession {
    /// A conversation with `set` and no skill started.
    #[must_use]
    pub fn new(set: Arc<SkillSet>) -> Self {
        Self {
            set,
            active: Arc::default(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Vec<(String, Policy)>> {
        // Each update is one push, so a poisoned lock holds consistent data.
        self.active.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The skills.
    #[must_use]
    pub fn skills(&self) -> &SkillSet {
        &self.set
    }

    /// The names of the started skills, in the order they started.
    #[must_use]
    pub fn active(&self) -> Vec<String> {
        self.lock().iter().map(|(name, _)| name.clone()).collect()
    }

    /// Starts the skill `name`, the model's choice or the host's (a host may start any skill, even one the model may
    /// not): returns what the model should read.
    ///
    /// # Errors
    ///
    /// No skill of that name, or its file cannot be read any more.
    pub fn activate(&self, name: &str) -> Result<String, Problem> {
        let skill = self.set.get(name).ok_or_else(|| Problem {
            path: name.into(),
            message: format!("no skill is named `{name}`"),
        })?;
        let text = activation(skill, &skill.instructions()?);
        let mut active = self.lock();
        if !active.iter().any(|(started, _)| started == name) {
            active.push((name.to_owned(), allowed_policy(&skill.allowed_tools)));
        }
        Ok(text)
    }

    /// The `skill` tool, for the agent's registry.
    #[must_use]
    pub fn tool(&self) -> Arc<dyn Tool> {
        let names: Vec<&str> = self
            .set
            .iter()
            .filter(|skill| skill.model_invocable)
            .map(|skill| skill.name.as_str())
            .collect();
        let schema = json!({
            "type": "object",
            "properties": {"name": {"type": "string", "enum": names, "description": "The skill to start."}},
            "required": ["name"],
            "additionalProperties": false
        });
        let spec = ToolSpec::new(
            SKILL_TOOL,
            "Starts a skill: returns its instructions and the files beside it. The skills are listed in the system \
             prompt.",
            schema,
        );
        Arc::new(SkillTool {
            spec,
            session: self.clone(),
        })
    }

    /// The approver to give the agent: a call a started skill allows runs; any other goes to `fallback` (the host's
    /// approver), or is denied without one.
    #[must_use]
    pub fn approver(&self, fallback: Option<Arc<dyn Approver>>) -> SkillApprover {
        SkillApprover {
            session: self.clone(),
            fallback,
        }
    }

    /// The started skill that allows `request`, if any.
    fn allowing(&self, request: &ApprovalRequest) -> Option<String> {
        self.lock()
            .iter()
            .find(|(_, policy)| policy.decide(&request.name, &request.input, false).0 == Decision::Allow)
            .map(|(name, _)| name.clone())
    }
}

/// Answers the calls the policy asks about, letting through those a started skill allows.
pub struct SkillApprover {
    session: SkillSession,
    fallback: Option<Arc<dyn Approver>>,
}

impl std::fmt::Debug for SkillApprover {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SkillApprover")
            .field("active", &self.session.active())
            .field("fallback", &self.fallback.is_some())
            .finish()
    }
}

impl Approver for SkillApprover {
    fn approve<'a>(&'a self, request: &'a ApprovalRequest) -> ApprovalFuture<'a> {
        // A danger is asked of the person every time: no skill answers it.
        if !request.each && self.session.allowing(request).is_some() {
            return Box::pin(std::future::ready(Approval::Once));
        }
        match &self.fallback {
            Some(fallback) => fallback.approve(request),
            None => Box::pin(std::future::ready(Approval::deny(format!(
                "{}; no started skill allows it, and no one is there to approve it",
                request.reason
            )))),
        }
    }
}

/// The policy that allows exactly what `entries` name, and nothing else.
fn allowed_policy(entries: &[String]) -> Policy {
    entries
        .iter()
        .fold(Policy::new(Mode::ReadOnly), |policy, entry| policy.allow(&rule(entry)))
}

/// An `allowed-tools` entry in the rule syntax of [`Policy`]: the usual tool names mapped, `cmd:*` read as `cmd *`.
#[must_use]
pub fn rule(entry: &str) -> String {
    let entry = entry.trim();
    let (tool, pattern) = match entry.split_once('(') {
        Some((tool, rest)) => (tool.trim(), rest.strip_suffix(')')),
        None => (entry, None),
    };
    let tool = match tool.to_ascii_lowercase().as_str() {
        "read" => "read_file".to_owned(),
        "write" => "write_file".to_owned(),
        "edit" | "multiedit" => "edit_file".to_owned(),
        "ls" => "list_dir".to_owned(),
        known @ ("bash" | "grep" | "glob") => known.to_owned(),
        _ => tool.to_owned(),
    };
    match pattern {
        Some(pattern) => {
            let pattern = pattern
                .strip_suffix(":*")
                .map_or_else(|| pattern.to_owned(), |head| format!("{head} *"));
            format!("{tool}({pattern})")
        }
        None => tool,
    }
}

/// What the model reads when `skill` starts.
fn activation(skill: &Skill, instructions: &str) -> String {
    let mut files = Vec::new();
    list_files(&skill.dir, &skill.dir, &mut files);
    files.sort();
    let shown = files.len().min(MAX_FILES);
    let mut listing = files[..shown].join("\n");
    if files.len() > shown {
        // Writing to a `String` cannot fail.
        let _ = write!(listing, "\n... and {} more", files.len() - shown);
    }
    let files = if listing.is_empty() { "none".to_owned() } else { listing };
    format!(
        "The skill `{}` is started. Its folder: {}\nFiles beside it:\n{files}\n\n{instructions}",
        skill.name,
        skill.dir.display()
    )
}

/// The files under `dir`, relative to `root` with `/`, but `SKILL.md` itself; at most a few more than shown.
fn list_files(root: &Path, dir: &Path, files: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.filter_map(Result::ok) {
        if files.len() > MAX_FILES * 4 {
            return;
        }
        let path = entry.path();
        if entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            list_files(root, &path, files);
        } else if let Ok(relative) = path.strip_prefix(root)
            && relative != Path::new(SKILL_FILE)
        {
            files.push(relative.to_string_lossy().replace('\\', "/"));
        }
    }
}

/// The tool that starts a skill.
struct SkillTool {
    spec: ToolSpec,
    session: SkillSession,
}

impl Tool for SkillTool {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    fn call<'a>(&'a self, input: Value, _ctx: &'a ToolContext) -> ToolFuture<'a> {
        let output = match input.get("name").and_then(Value::as_str) {
            None => ToolOutput::error("`name` must be the name of a skill"),
            Some(name) => match self.session.skills().get(name) {
                Some(skill) if skill.model_invocable => match self.session.activate(name) {
                    Ok(text) => ToolOutput::text(text),
                    Err(problem) => ToolOutput::error(problem.to_string()),
                },
                _ => {
                    let names: Vec<&str> = self
                        .session
                        .skills()
                        .iter()
                        .filter(|skill| skill.model_invocable)
                        .map(|skill| skill.name.as_str())
                        .collect();
                    ToolOutput::error(format!(
                        "no skill `{name}` to start; the skills are: {}",
                        names.join(", ")
                    ))
                }
            },
        };
        Box::pin(std::future::ready(output))
    }

    fn read_only(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::rule;

    #[test]
    fn entries_become_rules() {
        assert_eq!(rule("Read"), "read_file");
        assert_eq!(rule("Bash(git status:*)"), "bash(git status *)");
        assert_eq!(rule("Bash(npm run test)"), "bash(npm run test)");
        assert_eq!(rule("Write(docs/*)"), "write_file(docs/*)");
        assert_eq!(rule("mcp__github__list_issues"), "mcp__github__list_issues");
    }
}
