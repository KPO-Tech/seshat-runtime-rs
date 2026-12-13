//! Local hooks: a command run before or after a matching tool call.
//!
//! The call goes to the command as JSON on its standard input (`event`, `hook`, `tool`, `tool_use_id`, `input`, and for a hook
//! after the call `output` and `is_error`). What the command says back:
//!
//! - **Before a call.** Exit 0 lets it through; exit 49 stops the whole turn; any other exit blocks the call, and so does a
//!   command that cannot start or runs past its timeout: a guard that fails open is not a guard. On exit 0 the standard output may
//!   be a JSON object: `{"decision": "deny", "reason": ...}` blocks, `{"halt": true, "reason": ...}` stops the turn,
//!   `{"updatedInput": {...}}` runs the call with other arguments (a JSON object, or a string holding one), and
//!   `{"context": "..."}` adds a text the model reads with the result.
//! - **After a call.** `{"context": "..."}` on exit 0 adds a text to the result; a non-zero exit adds the command's complaint to
//!   it (the call has run: it cannot be blocked any more).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use seshat_agent_loop::hooks::{AfterTool, BeforeTool, Hook, HookCall, HookFuture};
use seshat_agent_tools::ToolOutput;
use seshat_model_api::CancellationToken;
use seshat_tools_process::process::{Executor, HostExecutor, Outcome, ProcessCommand};
use seshat_tools_process::shell::Shell;

use crate::store::settings::SettingsStore;
use crate::turn::agents::matches_pattern;
use crate::util::invalid;

const HOOKS: &str = "hooks";
const DEFAULT_TIMEOUT_SECS: u64 = 10;
const MAX_TIMEOUT_SECS: u64 = 300;

/// When a hook runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum HookEvent {
    /// Before a matching tool call: it can allow, block, stop the turn, change the arguments and add context.
    #[default]
    PreToolUse,
    /// After a matching tool call has run: it can add context to the result.
    PostToolUse,
}

/// A hook as stored.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct PreToolHook {
    /// Its id: letters, digits, `-` and `_`.
    pub id: String,
    /// A name to show (and to say in the refusal).
    pub name: String,
    /// The tools it applies to: an exact name, `*`, or a prefix ending in `*`.
    #[serde(default = "any")]
    pub matcher: String,
    /// The shell command to run.
    pub command: String,
    /// How long it may take, in seconds (10 when absent).
    #[serde(default)]
    pub timeout_secs: Option<u64>,
    /// Whether it runs.
    #[serde(default = "yes")]
    pub enabled: bool,
    /// When it runs: before the call (the default) or after it.
    #[serde(default)]
    pub event: HookEvent,
}

fn any() -> String {
    "*".to_owned()
}

fn yes() -> bool {
    true
}

impl PreToolHook {
    /// An enabled hook on every tool, with the default timeout.
    #[must_use]
    pub fn new(id: impl Into<String>, name: impl Into<String>, command: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            matcher: any(),
            command: command.into(),
            timeout_secs: None,
            enabled: true,
            event: HookEvent::PreToolUse,
        }
    }

    /// This hook, run after the call instead of before it.
    #[must_use]
    pub fn after_the_call(mut self) -> Self {
        self.event = HookEvent::PostToolUse;
        self
    }
}

/// The hooks of a host.
#[derive(Clone, Copy)]
pub struct Hooks<'a> {
    settings: &'a SettingsStore,
}

impl std::fmt::Debug for Hooks<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Hooks").finish_non_exhaustive()
    }
}

impl<'a> Hooks<'a> {
    pub(crate) fn new(settings: &'a SettingsStore) -> Self {
        Self { settings }
    }

    /// Every hook, in the order they run.
    ///
    /// # Errors
    /// The settings cannot be read.
    pub fn list(&self) -> seshat_core_types::Result<Vec<PreToolHook>> {
        Ok(self.settings.get(HOOKS)?.unwrap_or_default())
    }

    /// Adds a hook, or replaces the one with the same id (its place is kept).
    ///
    /// # Errors
    /// The id is not a plain id, the command is empty, the timeout is zero or over 300 seconds, or the settings cannot
    /// be written.
    pub fn upsert(&self, hook: PreToolHook) -> seshat_core_types::Result<PreToolHook> {
        crate::util::safe_component(&hook.id)?;
        if hook.command.trim().is_empty() {
            return Err(invalid("a hook needs a command"));
        }
        if hook.timeout_secs.is_some_and(|t| t == 0 || t > MAX_TIMEOUT_SECS) {
            return Err(invalid("a hook's timeout is 1 to 300 seconds"));
        }
        let hook = PreToolHook {
            name: if hook.name.trim().is_empty() {
                hook.id.clone()
            } else {
                hook.name.trim().to_owned()
            },
            matcher: if hook.matcher.trim().is_empty() {
                any()
            } else {
                hook.matcher.trim().to_owned()
            },
            ..hook
        };
        let mut all = self.list()?;
        match all.iter_mut().find(|h| h.id == hook.id) {
            Some(slot) => *slot = hook.clone(),
            None => all.push(hook.clone()),
        }
        self.settings.set(HOOKS, &all)?;
        Ok(hook)
    }

    /// Deletes a hook; `false` when there was none.
    ///
    /// # Errors
    /// The settings cannot be read or written.
    pub fn remove(&self, id: &str) -> seshat_core_types::Result<bool> {
        let mut all = self.list()?;
        let before = all.len();
        all.retain(|h| h.id != id);
        if all.len() == before {
            return Ok(false);
        }
        self.settings.set(HOOKS, &all)?;
        Ok(true)
    }

    /// The hook a turn gives its agent, when some are enabled.
    pub(crate) fn runner(self, dir: PathBuf) -> seshat_core_types::Result<Option<Arc<dyn Hook>>> {
        let hooks: Vec<PreToolHook> = self.list()?.into_iter().filter(|h| h.enabled).collect();
        if hooks.is_empty() {
            return Ok(None);
        }
        Ok(Some(Arc::new(ShellHooks {
            hooks,
            shell: Shell::detect(),
            dir,
        })))
    }
}

struct ShellHooks {
    hooks: Vec<PreToolHook>,
    shell: Shell,
    dir: PathBuf,
}

/// What a hook's command answered, understood.
#[derive(Debug, PartialEq)]
pub(crate) enum Answer {
    /// Let the call through, perhaps with other arguments and some context.
    Allow {
        input: Option<Value>,
        context: Option<String>,
    },
    /// Do not run the call.
    Deny { reason: String },
    /// Do not run the call, and stop the turn.
    Halt { reason: String },
}

/// The exit code that stops the whole turn.
const HALT_EXIT: i32 = 49;

/// Reads what a command answered: its exit code, its standard output (JSON, or anything) and its standard error. A command that
/// exits non-zero blocks (or, with 49, stops the turn), and says why in its JSON `reason`, or its standard error.
pub(crate) fn interpret(name: &str, code: Option<i32>, stdout: &str, stderr: &str) -> Answer {
    let json: Option<Value> = serde_json::from_str::<Value>(stdout.trim())
        .ok()
        .filter(Value::is_object);
    let field = |key: &str| json.as_ref().and_then(|object| object.get(key));
    let said = field("reason")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty());
    let complaint = stderr.trim();
    let why = |fallback: String| -> String {
        match said.or(Some(complaint).filter(|text| !text.is_empty())) {
            Some(text) => format!("{fallback}: {text}"),
            None => fallback,
        }
    };
    match code {
        Some(0) => {
            if field("halt").and_then(Value::as_bool) == Some(true) {
                return Answer::Halt {
                    reason: why(format!("the hook `{name}` stopped the turn")),
                };
            }
            if field("decision").and_then(Value::as_str) == Some("deny") {
                return Answer::Deny {
                    reason: why(format!("the hook `{name}` refused the call")),
                };
            }
            // The new arguments: an object, or a string holding one (what the Go hooks wrote).
            let input = field("updatedInput").and_then(|value| match value {
                Value::Object(_) => Some(value.clone()),
                Value::String(text) => serde_json::from_str::<Value>(text).ok().filter(Value::is_object),
                _ => None,
            });
            let context = field("context")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_owned);
            Answer::Allow { input, context }
        }
        Some(HALT_EXIT) => Answer::Halt {
            reason: why(format!("the hook `{name}` stopped the turn")),
        },
        _ => Answer::Deny {
            reason: why(format!("the hook `{name}` refused the call")),
        },
    }
}

impl ShellHooks {
    /// Runs one hook with `payload` on its standard input; its answer, or `Deny` when it cannot run or runs too long.
    async fn run(&self, hook: &PreToolHook, payload: Value) -> Answer {
        let command = ProcessCommand::new(&self.shell.program, &self.dir)
            .args(self.shell.args.iter().cloned())
            .arg(&hook.command)
            .stdin(payload.to_string().into_bytes())
            .timeout(Duration::from_secs(hook.timeout_secs.unwrap_or(DEFAULT_TIMEOUT_SECS)));
        match HostExecutor.execute(&command, &CancellationToken::new()).await {
            Ok(output) => match output.outcome {
                Outcome::Exited { code } => interpret(&hook.name, code, &output.stdout, &output.stderr),
                Outcome::TimedOut => Answer::Deny {
                    reason: format!("the hook `{}` timed out, so the call is not allowed", hook.name),
                },
                _ => interpret(&hook.name, None, &output.stdout, &output.stderr),
            },
            Err(error) => Answer::Deny {
                reason: format!(
                    "the hook `{}` could not run ({}), so the call is not allowed",
                    hook.name,
                    error.message()
                ),
            },
        }
    }

    fn matching<'a>(&'a self, event: HookEvent, tool: &'a str) -> impl Iterator<Item = &'a PreToolHook> {
        self.hooks
            .iter()
            .filter(move |h| h.event == event && matches_pattern(&h.matcher, tool))
    }
}

impl Hook for ShellHooks {
    fn before_tool<'a>(&'a self, call: &'a HookCall) -> HookFuture<'a, BeforeTool> {
        Box::pin(async move {
            // The arguments as they are now: a hook sees what the one before it left.
            let mut input = call.input.clone();
            let mut changed = false;
            let mut context: Vec<String> = Vec::new();
            for hook in self.matching(HookEvent::PreToolUse, &call.name) {
                let payload = json!({
                    "event": "pre_tool_use", "hook": hook.id, "tool": call.name,
                    "tool_use_id": call.tool_use_id, "input": input,
                });
                match self.run(hook, payload).await {
                    Answer::Deny { reason } => return BeforeTool::Block { reason },
                    Answer::Halt { reason } => return BeforeTool::Halt { reason },
                    Answer::Allow {
                        input: new,
                        context: said,
                    } => {
                        if let Some(new) = new {
                            input = new;
                            changed = true;
                        }
                        context.extend(said);
                    }
                }
            }
            if changed || !context.is_empty() {
                BeforeTool::Modify {
                    input: changed.then_some(input),
                    context: (!context.is_empty()).then(|| context.join("\n")),
                }
            } else {
                BeforeTool::Continue
            }
        })
    }

    fn after_tool<'a>(&'a self, call: &'a HookCall, output: &'a ToolOutput) -> HookFuture<'a, AfterTool> {
        Box::pin(async move {
            let mut context: Vec<String> = Vec::new();
            for hook in self.matching(HookEvent::PostToolUse, &call.name) {
                let payload = json!({
                    "event": "post_tool_use", "hook": hook.id, "tool": call.name, "tool_use_id": call.tool_use_id,
                    "input": call.input, "output": output.text_content(), "is_error": output.is_error,
                });
                match self.run(hook, payload).await {
                    Answer::Allow {
                        context: Some(said), ..
                    } => context.push(said),
                    // The call has run: it cannot be blocked now, but the model is told what the hook complained of.
                    Answer::Deny { reason } | Answer::Halt { reason } => context.push(reason),
                    Answer::Allow { .. } => {}
                }
            }
            if context.is_empty() {
                AfterTool::Continue
            } else {
                AfterTool::AddContext(context.join("\n"))
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{Answer, interpret};

    #[test]
    fn exit_codes_decide_and_json_adds_what_they_cannot_say() {
        // 0 allows, with nothing to add.
        assert_eq!(
            interpret("h", Some(0), "", ""),
            Answer::Allow {
                input: None,
                context: None
            }
        );
        assert_eq!(
            interpret("h", Some(0), "not json at all", ""),
            Answer::Allow {
                input: None,
                context: None
            }
        );
        // Any other exit blocks, saying why with the command's complaint.
        assert_eq!(
            interpret("lint", Some(2), "", "tabs are not allowed\n"),
            Answer::Deny {
                reason: "the hook `lint` refused the call: tabs are not allowed".into()
            }
        );
        assert_eq!(
            interpret("lint", Some(1), "", ""),
            Answer::Deny {
                reason: "the hook `lint` refused the call".into()
            }
        );
        // 49 stops the turn.
        assert_eq!(
            interpret("guard", Some(49), "", "outside office hours"),
            Answer::Halt {
                reason: "the hook `guard` stopped the turn: outside office hours".into()
            }
        );
    }

    #[test]
    fn a_json_answer_can_deny_halt_rewrite_and_add_context() {
        assert_eq!(
            interpret("h", Some(0), r#"{"decision":"deny","reason":"no secrets"}"#, ""),
            Answer::Deny {
                reason: "the hook `h` refused the call: no secrets".into()
            }
        );
        assert_eq!(
            interpret("h", Some(0), r#"{"halt":true,"reason":"enough"}"#, ""),
            Answer::Halt {
                reason: "the hook `h` stopped the turn: enough".into()
            }
        );
        assert_eq!(
            interpret(
                "h",
                Some(0),
                r#"{"updatedInput":{"path":"safe.txt"},"context":"  path changed  "}"#,
                ""
            ),
            Answer::Allow {
                input: Some(json!({"path": "safe.txt"})),
                context: Some("path changed".into())
            }
        );
        // The Go hooks wrote the new arguments as a string holding the JSON.
        assert_eq!(
            interpret("h", Some(0), r#"{"updatedInput":"{\"path\":\"a.txt\"}"}"#, ""),
            Answer::Allow {
                input: Some(json!({"path": "a.txt"})),
                context: None
            }
        );
        // New arguments that are not an object are ignored, and "allow" is the same as saying nothing.
        assert_eq!(
            interpret("h", Some(0), r#"{"decision":"allow","updatedInput":"nope"}"#, ""),
            Answer::Allow {
                input: None,
                context: None
            }
        );
        // A command that did not exit (killed by a signal) blocks.
        assert!(matches!(interpret("h", None, "", ""), Answer::Deny { .. }));
    }
}
