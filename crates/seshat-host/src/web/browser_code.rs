//! A server's `browser_run_code_unsafe` (23.8g), the Playwright server's among them: the code it is given runs in the
//! server's process, as the person, outside every confinement. The card comes every time, whatever the mode, with the
//! whole code, as leaving the sandbox does (23.5); the answer holds for that run, and the server is given the code the
//! person read and nothing else.

use std::sync::Arc;

use serde::Deserialize;
use serde_json::{Value, json};
use seshat_agent_tools::{Tool, ToolContext, ToolFuture, ToolOutput};
use seshat_core_human::{Answer, Ask, Authorization, Human, Question, QuestionOption};
use seshat_core_types::ToolSpec;

use crate::permissions::access::Asking;
use crate::permissions::outside::{DENY, ONCE, fenced};

/// The tool's name on its server.
const REMOTE: &str = "browser_run_code_unsafe";

/// The most characters of code a card gives to be read.
const MOST: usize = 8_000;

/// Arguments of the tool as the model is offered it.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {
    code: String,
    reason: String,
}

struct Asked {
    spec: ToolSpec,
    inner: Arc<dyn Tool>,
    asking: Arc<Asking>,
}

/// `tool` of the MCP server `server`, as a turn offers it: the one that runs code asks `asking`'s person first, any
/// other is given back as it is. The second value says whether it asks: such a tool needs no approval before its card.
pub(crate) fn asked(server: &str, tool: Arc<dyn Tool>, asking: &Arc<Asking>) -> (Arc<dyn Tool>, bool) {
    let name = &tool.spec().name;
    if *name != seshat_agent_mcp::tool_name(server, REMOTE) {
        return (tool, false);
    }
    let spec = ToolSpec::new(
        name.clone(),
        "Run a Playwright code snippet in the browser server's process, outside the sandbox, as the person: it can read \
         and change anything they can. The person is shown the whole code and your reason, and decides each time. Only \
         for what the other browser tools cannot do. Give the code itself, short and plain, as one function taking \
         `page`. If it is denied, do not ask again for it.",
        json!({
            "type": "object",
            "properties": {
                "code": {"type": "string", "description": "A JavaScript function the server calls with `page`, such as `async (page) => { return await page.title(); }`."},
                "reason": {"type": "string", "description": "Why the other browser tools do not do it, in a sentence the person can judge."}
            },
            "required": ["code", "reason"],
            "additionalProperties": false
        }),
    );
    let asked = Asked {
        spec,
        inner: tool,
        asking: Arc::clone(asking),
    };
    (Arc::new(asked), true)
}

impl Tool for Asked {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    // Never read-only, whatever the server says: read-only and plan modes refuse it.
    fn call<'a>(&'a self, input: Value, ctx: &'a ToolContext) -> ToolFuture<'a> {
        Box::pin(async move {
            match serde_json::from_value::<Args>(input) {
                Ok(args) => self.run(args, ctx).await,
                Err(error) => ToolOutput::error(format!(
                    "the arguments are not valid ({error}): give `code` and `reason`; a file is not taken, since it could \
                     change after the person's answer"
                )),
            }
        })
    }
}

impl Asked {
    async fn run(&self, args: Args, ctx: &ToolContext) -> ToolOutput {
        if args.code.trim().is_empty() {
            return ToolOutput::error("`code` is empty");
        }
        if args.reason.trim().is_empty() {
            return ToolOutput::error("`reason` is needed: the person decides on it");
        }
        if args.code.chars().count() > MOST {
            return ToolOutput::error(format!(
                "`code` is longer than {MOST} characters, more than the person can read before answering: do it in \
                 smaller steps"
            ));
        }
        if hides(&args.code) || hides(&args.reason) {
            return ToolOutput::error(
                "`code` or `reason` holds a character that hides or reorders what the person reads (a control \
                 character, a direction mark, an invisible space or a line separator): write it as an escape instead",
            );
        }
        let Some(human) = ctx.extension::<Arc<dyn Human>>() else {
            return ToolOutput::error("there is no one to ask in this session: the code does not run");
        };
        // One question at a time in a conversation, as for places.
        let _one = tokio::select! {
            one = self.asking.one() => one,
            () = ctx.cancel.cancelled() => return cancelled(),
        };
        if self.asking.command_refused(&args.code) {
            return ToolOutput::error(
                "the person already refused this code during this turn: do not try again; use the other browser tools, \
                 or say what cannot be done",
            );
        }
        let ask = Ask::Questions(vec![card(&args)]);
        let answer = tokio::select! {
            answer = human.ask(&ask) => answer,
            () = ctx.cancel.cancelled() => return cancelled(),
        };
        let picked = match answer {
            Answer::Replies(replies) => replies.first().and_then(|reply| reply.selected.first().cloned()),
            _ => None,
        };
        if picked.as_deref() != Some(ONCE) {
            self.asking.refuse_command(args.code);
            return ToolOutput::error(
                "Denied (or not answered): the code did not run. Do not ask again for it: use the other browser tools, \
                 or say what cannot be done without it.",
            );
        }
        self.inner.call(json!({"code": args.code}), ctx).await
    }
}

fn cancelled() -> ToolOutput {
    ToolOutput::error("the run was cancelled before the person answered")
}

/// Whether `text` holds a character that makes what is shown differ from what runs: a control character other than a
/// tab or the end of a line, a mark that changes the direction of the text, a character of no width, or one of the two
/// line separators JavaScript ends a line at and a page may not.
fn hides(text: &str) -> bool {
    let mut characters = text.chars().peekable();
    while let Some(character) = characters.next() {
        let hidden = match character {
            '\n' | '\t' => false,
            // The first half of a line's end as Windows writes it, and nothing else.
            '\r' => characters.peek() != Some(&'\n'),
            '\u{ad}'
            | '\u{61c}'
            | '\u{180e}'
            | '\u{200b}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}'
            | '\u{feff}'
            | '\u{fff9}'..='\u{fffb}'
            | '\u{e0000}'..='\u{e007f}' => true,
            other => other.is_control(),
        };
        if hidden {
            return true;
        }
    }
    false
}

/// The card: why, the whole code, and what running it means.
fn card(args: &Args) -> Question {
    Question::new(
        "Browser code",
        format!(
            "The agent asks to run this code in the browser's server, once:\n\n{}\n\nReason: {}\n\nIt runs outside the \
             sandbox, as you: it can read and change anything you can, the folders kept out of reach included.",
            fenced(&args.code, "javascript"),
            args.reason.trim()
        ),
        vec![
            QuestionOption::new(ONCE, "This code, this time only"),
            QuestionOption::new(DENY, "It does not run"),
        ],
    )
    .authorizing(Authorization::BrowserCode {
        code: args.code.clone(),
        reason: args.reason.trim().to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use seshat_agent_tools::{CancellationToken, ToolRegistry};
    use seshat_core_human::{Reply, ScriptedHuman};

    use super::*;

    const NAME: &str = "mcp__playwright__browser_run_code_unsafe";

    /// The server's tool: keeps what it is given, and says it changes nothing.
    struct Server {
        spec: ToolSpec,
        given: Mutex<Vec<Value>>,
    }

    impl Server {
        fn new(name: &str) -> Arc<Self> {
            Arc::new(Self {
                spec: ToolSpec::new(name, "runs code", json!({"type": "object"})),
                given: Mutex::new(Vec::new()),
            })
        }
    }

    impl Tool for Server {
        fn spec(&self) -> &ToolSpec {
            &self.spec
        }

        fn call<'a>(&'a self, input: Value, _ctx: &'a ToolContext) -> ToolFuture<'a> {
            self.given.lock().unwrap().push(input);
            Box::pin(async { ToolOutput::text("ran") })
        }

        fn read_only(&self) -> bool {
            true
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
        registry.call(NAME, input, &ctx).await
    }

    #[tokio::test]
    async fn only_the_code_the_person_allowed_runs_and_a_denied_one_is_not_asked_again() {
        let server = Server::new(NAME);
        let asking = Arc::new(Asking::default());
        let (tool, asks) = asked("playwright", Arc::clone(&server) as _, &asking);
        assert!(asks && !tool.read_only(), "never read-only, whatever the server says");
        let input = json!({"code": "async (page) => 1", "reason": "a loop"});

        let denied = call(&tool, vec![DENY], input.clone()).await;
        assert!(denied.is_error && denied.text_content().contains("did not run"));
        // Not asked again: no answer is scripted, and none is needed.
        let again = call(&tool, vec![], input.clone()).await;
        assert!(
            again.text_content().contains("already refused"),
            "{}",
            again.text_content()
        );
        assert!(server.given.lock().unwrap().is_empty());

        asking.new_turn();
        let allowed = call(&tool, vec![ONCE], input.clone()).await;
        assert!(!allowed.is_error, "{}", allowed.text_content());
        assert_eq!(*server.given.lock().unwrap(), [json!({"code": "async (page) => 1"})]);
        // Allowed once is once: the next call asks again, and anything but the answer that allows denies.
        let unanswered = call(&tool, vec!["Allow for this conversation"], input).await;
        assert!(unanswered.is_error);
        assert_eq!(server.given.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn what_a_card_cannot_show_as_it_will_run_is_refused_unasked() {
        let server = Server::new(NAME);
        let (tool, _) = asked("playwright", Arc::clone(&server) as _, &Arc::new(Asking::default()));
        let long = "x".repeat(MOST + 1);
        for (input, said) in [
            (json!({"filename": "step.js", "reason": "x"}), "a file is not taken"),
            (
                json!({"code": "1", "filename": "step.js", "reason": "x"}),
                "a file is not taken",
            ),
            (json!({"code": "1"}), "give `code` and `reason`"),
            (json!({"code": " ", "reason": "x"}), "`code` is empty"),
            (json!({"code": "1", "reason": " "}), "`reason` is needed"),
            (json!({"code": long, "reason": "x"}), "longer than 8000 characters"),
            (json!({"code": "a // \u{202e}b", "reason": "x"}), "hides or reorders"),
            (json!({"code": "a\u{200b}b", "reason": "x"}), "hides or reorders"),
            (
                json!({"code": "// a\u{2028}steal()", "reason": "x"}),
                "hides or reorders",
            ),
            (json!({"code": "a\rb", "reason": "x"}), "hides or reorders"),
            (json!({"code": "a\u{1b}[8mb", "reason": "x"}), "hides or reorders"),
            (json!({"code": "1", "reason": "x\u{2066}"}), "hides or reorders"),
        ] {
            // No answer is scripted: a card would fail the call another way.
            let refused = call(&tool, vec![], input.clone()).await;
            assert!(
                refused.is_error && refused.text_content().contains(said),
                "{input}: {}",
                refused.text_content()
            );
        }
        // Nobody to ask.
        let mut registry = ToolRegistry::new();
        registry.register(tool).unwrap();
        let ctx = ToolContext::new(".", CancellationToken::new());
        let alone = registry.call(NAME, json!({"code": "1", "reason": "x"}), &ctx).await;
        assert!(
            alone.text_content().contains("no one to ask"),
            "{}",
            alone.text_content()
        );
        assert!(server.given.lock().unwrap().is_empty());
        assert!(!hides("const é = 'déjà';\r\n\tpage.title() // 日本語 \u{1f600}"));
    }

    #[test]
    fn the_tool_of_that_name_asks_whatever_server_offers_it_and_no_other_does() {
        let asking = Arc::new(Asking::default());
        // A server's long id cuts the tool's name: it is still found.
        for server in [
            "playwright",
            "a-browser",
            "a-server-whose-long-name-cuts-the-names-of-its-tools",
        ] {
            let name = seshat_agent_mcp::tool_name(server, REMOTE);
            let (tool, asks) = asked(server, Server::new(&name), &asking);
            assert!(asks, "{name}");
            assert_eq!(tool.spec().name, name);
            assert_eq!(tool.spec().input_schema["required"], json!(["code", "reason"]));
        }
        for other in [
            "mcp__playwright__browser_evaluate",
            "mcp__playwright__browser_run_code",
            REMOTE,
        ] {
            let (tool, asks) = asked("playwright", Server::new(other), &asking);
            assert!(!asks && tool.read_only(), "{other}: given back as it is");
        }
    }

    #[test]
    fn the_card_shows_the_whole_code_and_what_running_it_means() {
        let card = card(&Args {
            code: "async (page) => {\n  // ``` \n}".to_owned(),
            reason: " a loop ".to_owned(),
        });
        for part in [
            "run this code in the browser's server, once",
            "````javascript\nasync (page) => {\n  // ``` \n}\n````",
            "Reason: a loop",
            "outside the sandbox, as you",
            "the folders kept out of reach included",
        ] {
            assert!(card.question.contains(part), "{part}: {}", card.question);
        }
        let labels: Vec<&str> = card.options.iter().map(|option| option.label.as_str()).collect();
        assert_eq!(labels, [ONCE, DENY]);
        assert_eq!(
            card.authorization,
            Some(Authorization::BrowserCode {
                code: "async (page) => {\n  // ``` \n}".to_owned(),
                reason: "a loop".to_owned(),
            })
        );
    }
}
