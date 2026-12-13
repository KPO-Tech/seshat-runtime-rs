//! `run_outside_sandbox` (23.5): one command let out of the sandbox's confinement of writes, when the person approves
//! it. The card comes every time, whatever the mode, with the whole command; the answer holds for that run. The folders
//! kept unreadable stay refused to it (`seshat-sandboxd`, protocol 1.4).

use std::sync::Arc;

use serde::Deserialize;
use serde_json::{Value, json};
use seshat_agent_tools::{CancellationToken, Tool, ToolContext, ToolFuture, ToolOutput, Typed};
use seshat_core_human::{Answer, Ask, Authorization, Human, Question, QuestionOption};
use seshat_core_types::ToolSpec;
use seshat_tools_process::process::{ExecFuture, Executor, ProcessCommand};
use seshat_tools_process::shell::{Bash, Shell};

use crate::permissions::access::Asking;

/// The tool's name.
pub(crate) const RUN_OUTSIDE_SANDBOX: &str = "run_outside_sandbox";

pub(crate) const ONCE: &str = "Run it once";
pub(crate) const DENY: &str = "Deny";

/// Arguments of `run_outside_sandbox`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {
    /// Not named `command`: the permission rules take that for a shell's, and would put an approval before the card.
    script: String,
    reason: String,
    #[serde(default)]
    shell: Option<String>,
    #[serde(default)]
    timeout_secs: Option<u64>,
}

/// An executor that lets every command it is given out of the confinement of writes.
struct LetOut(Arc<dyn Executor>);

impl Executor for LetOut {
    fn execute<'a>(&'a self, command: &'a ProcessCommand, cancel: &'a CancellationToken) -> ExecFuture<'a> {
        Box::pin(async move {
            let command = command.clone().unconfined();
            self.0.execute(&command, cancel).await
        })
    }
}

struct RunOutside {
    spec: ToolSpec,
    /// The shells of this system, the first the one taken when the model names none.
    shells: Vec<Typed<Bash>>,
    asking: Arc<Asking>,
}

/// The tool, running through `executor` (the sandbox's) what the person allows; `asking` is the conversation's.
pub(crate) fn tool(executor: &Arc<dyn Executor>, shells: Vec<Shell>, asking: Arc<Asking>) -> Arc<dyn Tool> {
    let outside: Arc<dyn Executor> = Arc::new(LetOut(Arc::clone(executor)));
    let shells: Vec<Typed<Bash>> = shells
        .into_iter()
        .map(|shell| Typed::new(Bash::new(shell).with_executor(Arc::clone(&outside))))
        .collect();
    let names: Vec<&str> = shells.iter().map(|shell| shell.spec().name.as_str()).collect();
    let spec = ToolSpec::new(
        RUN_OUTSIDE_SANDBOX,
        "Run one command outside the sandbox, as the person: it can write wherever they can and finds their tools' own \
         settings and caches; the folders kept out of reach stay refused to it. The person is shown the whole command \
         and your reason, and decides each time. Only for a command that cannot work confined: it must write system or \
         tool folders, open a window, use a tool's real settings, or the sandbox says it cannot work in the folder. \
         Try it confined first (and request_permissions for a folder to write). If it is denied, do not ask again for \
         it. It runs in the foreground.",
        json!({
            "type": "object",
            "properties": {
                "script": {"type": "string", "description": "The command to run, in the shell's language. It runs in the working directory."},
                "reason": {"type": "string", "description": "Why it cannot run confined, in a sentence the person can judge."},
                "shell": {"type": "string", "enum": names, "description": "The shell to run it with. Default: the first."},
                "timeout_secs": {"type": "integer", "description": "Seconds before it is stopped. Default: 120; at most 600."}
            },
            "required": ["script", "reason"],
            "additionalProperties": false
        }),
    );
    Arc::new(RunOutside { spec, shells, asking })
}

impl Tool for RunOutside {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    fn call<'a>(&'a self, input: Value, ctx: &'a ToolContext) -> ToolFuture<'a> {
        Box::pin(async move {
            match serde_json::from_value::<Args>(input) {
                Ok(args) => self.run(args, ctx).await,
                Err(error) => ToolOutput::error(format!("the arguments are not valid: {error}")),
            }
        })
    }
}

impl RunOutside {
    async fn run(&self, args: Args, ctx: &ToolContext) -> ToolOutput {
        if args.script.trim().is_empty() {
            return ToolOutput::error("`script` is empty");
        }
        if args.reason.trim().is_empty() {
            return ToolOutput::error("`reason` is needed: the person decides on it");
        }
        let shell = match &args.shell {
            None => self.shells.first(),
            Some(name) => self.shells.iter().find(|shell| &shell.spec().name == name),
        };
        let Some(shell) = shell else {
            return ToolOutput::error("there is no such shell here");
        };
        let Some(human) = ctx.extension::<Arc<dyn Human>>() else {
            return ToolOutput::error(
                "there is no one to ask in this session: the command does not run outside the sandbox",
            );
        };
        // One question at a time in a conversation, as for places.
        let _one = tokio::select! {
            one = self.asking.one() => one,
            () = ctx.cancel.cancelled() => return cancelled(),
        };
        if self.asking.command_refused(&args.script) {
            return ToolOutput::error(
                "the person already refused this command during this turn: do not try again; find another way, or say \
                 what cannot be done",
            );
        }
        let ask = Ask::Questions(vec![card(&args, &shell.spec().name)]);
        let answer = tokio::select! {
            answer = human.ask(&ask) => answer,
            () = ctx.cancel.cancelled() => return cancelled(),
        };
        let picked = match answer {
            Answer::Replies(replies) => replies.first().and_then(|reply| reply.selected.first().cloned()),
            _ => None,
        };
        if picked.as_deref() != Some(ONCE) {
            self.asking.refuse_command(args.script);
            return ToolOutput::error(
                "Denied (or not answered): the command did not run. Do not ask again for it: find another way, or say \
                 what cannot be done without it.",
            );
        }
        let mut input = json!({"command": args.script});
        if let Some(seconds) = args.timeout_secs {
            input["timeout_secs"] = seconds.into();
        }
        shell.call(input, ctx).await
    }
}

fn cancelled() -> ToolOutput {
    ToolOutput::error("the run was cancelled before the person answered")
}

/// The card: the whole command, why, and what letting it out means.
fn card(args: &Args, shell: &str) -> Question {
    Question::new(
        "Sandbox",
        format!(
            "The agent asks to run this command outside the sandbox, once:\n\n{}\n\nReason: {}\n\nIt runs as you: it \
             can change any file you can. The folders kept out of reach stay refused to it, but a command written to \
             get around that could.",
            fenced(&args.script, shell),
            args.reason.trim()
        ),
        vec![
            QuestionOption::new(ONCE, "This command, this time only"),
            QuestionOption::new(DENY, "It does not run"),
        ],
    )
    .authorizing(Authorization::OutsideSandbox {
        script: args.script.clone(),
        shell: shell.to_owned(),
        reason: args.reason.trim().to_owned(),
    })
}

/// `script` between fences, as Markdown writes code, for a page that colours it: a fence longer than any run of
/// backticks in it, so that nothing in the command ends it early.
pub(crate) fn fenced(script: &str, language: &str) -> String {
    let longest = script.split(|c| c != '`').map(str::len).max().unwrap_or_default();
    let fence = "`".repeat(longest.max(2) + 1);
    format!("{fence}{language}\n{script}\n{fence}")
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use seshat_agent_tools::ToolRegistry;
    use seshat_core_human::{Reply, ScriptedHuman};
    use seshat_tools_process::process::{Outcome, ProcessOutput};

    use super::*;

    /// Keeps each command it is given, and whether it was let out.
    #[derive(Default)]
    struct Commands(Mutex<Vec<(String, bool)>>);

    impl Executor for Commands {
        fn execute<'a>(&'a self, command: &'a ProcessCommand, _cancel: &'a CancellationToken) -> ExecFuture<'a> {
            let script = command
                .arguments()
                .last()
                .map(|last| last.to_string_lossy().into_owned());
            self.0
                .lock()
                .unwrap()
                .push((script.unwrap_or_default(), command.is_unconfined()));
            Box::pin(async {
                Ok(ProcessOutput::new(
                    Outcome::Exited { code: Some(0) },
                    "done".to_owned(),
                    String::new(),
                ))
            })
        }
    }

    async fn call(tool: &Arc<dyn Tool>, answers: Vec<&str>, input: Value) -> ToolOutput {
        let mut registry = ToolRegistry::new();
        registry.register(Arc::clone(tool)).unwrap();
        let answers = answers
            .into_iter()
            .map(|label| Answer::Replies(vec![Reply::selected([label])]));
        let human: Arc<dyn Human> = Arc::new(ScriptedHuman::new(answers.collect::<Vec<_>>()));
        let ctx = ToolContext::new(".", CancellationToken::new()).with_extension(human);
        registry.call(RUN_OUTSIDE_SANDBOX, input, &ctx).await
    }

    #[tokio::test]
    async fn only_an_approved_command_runs_let_out_and_a_denied_one_is_not_asked_again() {
        let ran = Arc::new(Commands::default());
        let executor: Arc<dyn Executor> = Arc::clone(&ran) as _;
        let asking = Arc::new(Asking::default());
        let tool = tool(&executor, vec![Shell::posix("sh")], Arc::clone(&asking));
        let input = json!({"script": "touch /etc/x", "reason": "a system folder"});

        let denied = call(&tool, vec![DENY], input.clone()).await;
        assert!(denied.is_error && denied.text_content().contains("did not run"));
        // Not asked again: no answer is scripted, and none is needed.
        let again = call(&tool, vec![], input.clone()).await;
        assert!(
            again.text_content().contains("already refused"),
            "{}",
            again.text_content()
        );
        assert!(ran.0.lock().unwrap().is_empty());

        asking.new_turn();
        let allowed = call(&tool, vec![ONCE], input.clone()).await;
        assert!(!allowed.is_error, "{}", allowed.text_content());
        assert_eq!(*ran.0.lock().unwrap(), [("touch /etc/x".to_owned(), true)]);

        // Allowed once is once: the next call asks again.
        let unanswered = call(&tool, vec!["something else"], input).await;
        assert!(unanswered.is_error);
        assert_eq!(ran.0.lock().unwrap().len(), 1);

        for (input, said) in [
            (json!({"script": " ", "reason": "x"}), "`script` is empty"),
            (json!({"script": "x", "reason": " "}), "`reason` is needed"),
            (json!({"script": "x", "reason": "y", "shell": "fish"}), "no such shell"),
        ] {
            asking.new_turn();
            let refused = call(&tool, vec![], input).await;
            assert!(refused.text_content().contains(said), "{}", refused.text_content());
        }
        // Nobody to ask.
        let mut registry = ToolRegistry::new();
        registry.register(tool).unwrap();
        let ctx = ToolContext::new(".", CancellationToken::new());
        let alone = registry
            .call(RUN_OUTSIDE_SANDBOX, json!({"script": "x", "reason": "y"}), &ctx)
            .await;
        assert!(
            alone.text_content().contains("no one to ask"),
            "{}",
            alone.text_content()
        );
        assert_eq!(ran.0.lock().unwrap().len(), 1);
    }

    #[test]
    fn nothing_in_a_command_ends_its_fence() {
        assert_eq!(fenced("ls", "bash"), "```bash\nls\n```");
        assert_eq!(
            fenced("echo '```'; echo ````", "powershell"),
            "`````powershell\necho '```'; echo ````\n`````"
        );
    }

    #[test]
    fn the_card_shows_the_whole_command_and_what_letting_it_out_means() {
        let args = Args {
            script: "first line\nsecond line".to_owned(),
            reason: " it must ".to_owned(),
            shell: None,
            timeout_secs: None,
        };
        let card = card(&args, "bash");
        for part in [
            "run this command outside the sandbox, once",
            "```bash\nfirst line\nsecond line\n```",
            "Reason: it must",
            "it can change any file you can",
            "written to get around that could",
        ] {
            assert!(card.question.contains(part), "{part}: {}", card.question);
        }
        let labels: Vec<&str> = card.options.iter().map(|option| option.label.as_str()).collect();
        assert_eq!(labels, [ONCE, DENY]);
        assert_eq!(
            card.authorization,
            Some(Authorization::OutsideSandbox {
                script: "first line\nsecond line".to_owned(),
                shell: "bash".to_owned(),
                reason: "it must".to_owned(),
            })
        );
    }
}
