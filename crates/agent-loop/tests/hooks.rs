//! Hooks: called before and after tool calls and at the start and end of turns; they block calls, add context, and
//! make the run go on.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::StreamExt;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use seshat_agent_loop::approval::{Approval, ScriptedApprover};
use seshat_agent_loop::hooks::{AfterTool, BeforeTool, Hook, HookCall, HookFuture, TurnEnd, TurnStart};
use seshat_agent_loop::permissions::Policy;
use seshat_agent_loop::{Agent, AgentEvent, AgentOutcome, Limits, NOT_RUN_CANCELLED, Stop};
use seshat_agent_tools::{ToolContext, ToolOutput, ToolRegistry, TypedTool};
use seshat_core_types::{ContentBlock, Event, Message, Role, StopReason, ToolResultContent, Usage};
use seshat_model_api::{CancellationToken, Model, ScriptedModel, Turn};

/// No arguments.
#[derive(Deserialize, JsonSchema)]
struct NoArgs {}

/// A tool that counts its runs.
struct Counted {
    name: &'static str,
    read_only: bool,
    ran: Arc<AtomicUsize>,
}

impl TypedTool for Counted {
    type Args = NoArgs;

    fn name(&self) -> &str {
        self.name
    }

    fn description(&self) -> &'static str {
        "Counts."
    }

    fn read_only(&self) -> bool {
        self.read_only
    }

    async fn run(&self, _args: NoArgs, _ctx: &ToolContext) -> ToolOutput {
        self.ran.fetch_add(1, Ordering::SeqCst);
        ToolOutput::text("ran")
    }
}

/// A hook configured for each test, that writes down every time it is called.
#[derive(Default)]
struct Recorder {
    label: &'static str,
    block: Vec<&'static str>,
    after: Option<&'static str>,
    start: Option<&'static str>,
    resumes: Mutex<VecDeque<&'static str>>,
    always_resume: bool,
    hang_before: bool,
    log: Arc<Mutex<Vec<String>>>,
}

impl Recorder {
    fn note(&self, what: &str) {
        self.log.lock().unwrap().push(format!("{}:{what}", self.label));
    }
}

impl Hook for Recorder {
    fn before_tool<'a>(&'a self, call: &'a HookCall) -> HookFuture<'a, BeforeTool> {
        self.note(&format!("before {}", call.name));
        if self.hang_before {
            return Box::pin(std::future::pending());
        }
        let blocked = self.block.contains(&call.name.as_str());
        Box::pin(async move {
            if blocked {
                BeforeTool::Block {
                    reason: format!("{} says no", self.label),
                }
            } else {
                BeforeTool::Continue
            }
        })
    }

    fn after_tool<'a>(&'a self, call: &'a HookCall, output: &'a ToolOutput) -> HookFuture<'a, AfterTool> {
        self.note(&format!("after {} {}", call.name, output.text_content()));
        let answer = self
            .after
            .map_or(AfterTool::Continue, |text| AfterTool::AddContext(text.to_owned()));
        Box::pin(std::future::ready(answer))
    }

    fn turn_start(&self, turn: u32) -> HookFuture<'_, TurnStart> {
        self.note(&format!("start {turn}"));
        let answer = self.start.map_or(TurnStart::Continue, |text| {
            TurnStart::AddContext(format!("{text} (turn {turn})"))
        });
        Box::pin(std::future::ready(answer))
    }

    fn turn_end<'a>(&'a self, message: &'a Message) -> HookFuture<'a, TurnEnd> {
        self.note(&format!("end {}", message.text()));
        let next = if self.always_resume {
            Some("keep going")
        } else {
            self.resumes.lock().unwrap().pop_front()
        };
        let answer = next.map_or(TurnEnd::Done, |text| TurnEnd::Resume(text.to_owned()));
        Box::pin(std::future::ready(answer))
    }
}

fn calls(names: &[&str]) -> Turn {
    let content = names
        .iter()
        .enumerate()
        .map(|(index, name)| ContentBlock::ToolUse {
            id: format!("c{index}").into(),
            name: (*name).to_owned(),
            input: json!({}),
            provider_data: None,
        })
        .collect();
    Turn::new().event(Event::MessageFinished {
        message: Message::new(Role::Assistant, content),
        stop_reason: StopReason::ToolUse,
        usage: Usage::default(),
    })
}

struct Setup {
    model: Arc<ScriptedModel>,
    agent: Agent,
    ran: Arc<AtomicUsize>,
}

fn setup(
    turns: Vec<Turn>,
    hooks: Vec<Recorder>,
    configure: impl FnOnce(seshat_agent_loop::AgentBuilder) -> seshat_agent_loop::AgentBuilder,
) -> Setup {
    let model = Arc::new(ScriptedModel::new(turns));
    let ran = Arc::new(AtomicUsize::new(0));
    let mut tools = ToolRegistry::new();
    tools
        .register_typed(Counted {
            name: "change",
            read_only: false,
            ran: Arc::clone(&ran),
        })
        .unwrap();
    tools
        .register_typed(Counted {
            name: "look",
            read_only: true,
            ran: Arc::clone(&ran),
        })
        .unwrap();
    let mut builder = Agent::builder()
        .shared_model(Arc::clone(&model) as Arc<dyn Model>)
        .tools(tools)
        .permissions(Policy::auto());
    for hook in hooks {
        builder = builder.hook(hook);
    }
    let agent = configure(builder).build().unwrap();
    Setup { model, agent, ran }
}

async fn run(agent: &Agent, cancel: CancellationToken) -> (Vec<AgentEvent>, AgentOutcome) {
    let mut stream = agent.stream(vec![Message::user("go")], cancel);
    let mut events = Vec::new();
    while let Some(event) = stream.next().await {
        match event.unwrap() {
            AgentEvent::Done(outcome) => return (events, outcome),
            other => events.push(other),
        }
    }
    panic!("no Done");
}

fn texts(message: &Message) -> Vec<Vec<String>> {
    message
        .tool_results()
        .map(|result| {
            result
                .content
                .iter()
                .filter_map(|part| match part {
                    ToolResultContent::Text { text } => Some(text.clone()),
                    _ => None,
                })
                .collect()
        })
        .collect()
}

fn texts_of(message: &Message) -> Vec<String> {
    message
        .content
        .iter()
        .filter_map(|block| block.as_text().map(str::to_owned))
        .collect()
}

#[tokio::test]
async fn a_hook_blocks_a_call_before_it_runs() {
    let hook = Recorder {
        label: "guard",
        block: vec!["change"],
        ..Recorder::default()
    };
    let s = setup(vec![calls(&["look", "change"]), Turn::text("ok")], vec![hook], |b| b);
    let (events, outcome) = run(&s.agent, CancellationToken::new()).await;
    assert_eq!(s.ran.load(Ordering::SeqCst), 1, "look ran, change did not");
    assert_eq!(
        texts(&outcome.messages[1]),
        [
            vec!["ran".to_owned()],
            vec!["blocked by a hook: guard says no".to_owned()]
        ]
    );
    assert!(
        events
            .iter()
            .any(|event| matches!(event, AgentEvent::Denied { name, .. } if name == "change"))
    );
    assert_eq!(outcome.denials, 1);
}

#[tokio::test]
async fn after_tool_context_reaches_the_model_with_the_output() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let hook = Recorder {
        label: "h",
        after: Some("note: the file is generated"),
        log: Arc::clone(&log),
        ..Recorder::default()
    };
    let s = setup(vec![calls(&["look"]), Turn::text("ok")], vec![hook], |b| b);
    let (_, outcome) = run(&s.agent, CancellationToken::new()).await;
    let expected = vec!["ran".to_owned(), "note: the file is generated".to_owned()];
    assert_eq!(texts(&outcome.messages[1]), [expected]);
    assert_eq!(
        s.model.requests()[1].messages[2],
        outcome.messages[1],
        "the model read it"
    );
    assert!(
        log.lock().unwrap().contains(&"h:after look ran".to_owned()),
        "the hook saw the output"
    );
}

#[tokio::test]
async fn turn_start_context_is_added_to_the_message_the_model_reads() {
    let hook = Recorder {
        label: "h",
        start: Some("today is Monday"),
        ..Recorder::default()
    };
    let s = setup(vec![calls(&["look"]), Turn::text("ok")], vec![hook], |b| b);
    let (_, outcome) = run(&s.agent, CancellationToken::new()).await;
    let requests = s.model.requests();
    assert_eq!(texts_of(&requests[0].messages[0]), ["go", "today is Monday (turn 1)"]);
    let second = requests[1].messages.last().unwrap();
    assert_eq!(second.tool_results().count(), 1);
    assert_eq!(
        texts_of(second),
        ["today is Monday (turn 2)"],
        "after the tool results, in the same message"
    );
    assert_eq!(&outcome.messages[1], second, "it stays in the transcript");
}

#[tokio::test]
async fn turn_end_can_make_the_model_go_on() {
    let hook = Recorder {
        label: "h",
        resumes: Mutex::new(VecDeque::from(["the tests still fail"])),
        ..Recorder::default()
    };
    let s = setup(
        vec![Turn::text("Done!"), Turn::text("Fixed for real.")],
        vec![hook],
        |b| b,
    );
    let (_, outcome) = run(&s.agent, CancellationToken::new()).await;
    assert_eq!((outcome.stop, outcome.turns), (Stop::Finished, 2));
    assert_eq!(
        s.model.requests()[1].messages.last().unwrap(),
        &Message::user("the tests still fail")
    );
    assert_eq!(outcome.final_text(), "Fixed for real.");
    assert_eq!(outcome.messages.len(), 3, "answer, the hook's message, answer");
}

#[tokio::test]
async fn a_hook_that_always_resumes_is_bounded_by_the_turn_limit() {
    let hook = Recorder {
        label: "h",
        always_resume: true,
        ..Recorder::default()
    };
    let turns = (0..10).map(|n| Turn::text(format!("done {n}"))).collect();
    let s = setup(turns, vec![hook], |b| b.limits(Limits::default().with_max_turns(3)));
    let (_, outcome) = run(&s.agent, CancellationToken::new()).await;
    assert_eq!((outcome.stop, outcome.turns), (Stop::MaxTurns, 3));
}

#[tokio::test]
async fn hooks_run_in_order_and_the_first_block_wins() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let first = Recorder {
        label: "a",
        block: vec!["change"],
        after: Some("from a"),
        log: Arc::clone(&log),
        ..Recorder::default()
    };
    let second = Recorder {
        label: "b",
        block: vec!["change"],
        after: Some("from b"),
        log: Arc::clone(&log),
        ..Recorder::default()
    };
    let s = setup(
        vec![calls(&["change", "look"]), Turn::text("ok")],
        vec![first, second],
        |b| b,
    );
    let (_, outcome) = run(&s.agent, CancellationToken::new()).await;
    assert_eq!(
        texts(&outcome.messages[1]),
        [
            vec!["blocked by a hook: a says no".to_owned()],
            vec!["ran".to_owned(), "from a".to_owned(), "from b".to_owned()]
        ]
    );
    let log = log.lock().unwrap().clone();
    let tools: Vec<&str> = log
        .iter()
        .map(String::as_str)
        .filter(|line| line.contains("before") || line.contains("after"))
        .collect();
    assert_eq!(
        tools,
        [
            "a:before change",
            "a:before look",
            "b:before look",
            "a:after look ran",
            "b:after look ranfrom a"
        ]
    );
}

#[tokio::test]
async fn hooks_see_approved_calls_but_not_denied_ones() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let hook = Recorder {
        label: "h",
        block: vec!["change"],
        log: Arc::clone(&log),
        ..Recorder::default()
    };
    let approver = Arc::new(ScriptedApprover::new([Approval::Once]));
    let s = setup(vec![calls(&["change", "look"]), Turn::text("ok")], vec![hook], |b| {
        b.permissions(Policy::default().deny("look")).shared_approver(approver)
    });
    let (_, outcome) = run(&s.agent, CancellationToken::new()).await;
    assert_eq!(s.ran.load(Ordering::SeqCst), 0);
    assert_eq!(
        texts(&outcome.messages[1]),
        [
            vec!["blocked by a hook: h says no".to_owned()],
            vec!["denied by the permission policy: the rule `look`".to_owned()]
        ]
    );
    let seen: Vec<String> = log
        .lock()
        .unwrap()
        .iter()
        .filter(|line| line.contains("before"))
        .cloned()
        .collect();
    assert_eq!(
        seen,
        ["h:before change"],
        "asked after the approval; never about the denied call"
    );
}

#[tokio::test]
async fn a_hook_that_never_answers_does_not_hold_a_cancelled_run() {
    let hook = Recorder {
        label: "h",
        hang_before: true,
        ..Recorder::default()
    };
    let s = setup(vec![calls(&["change"]), Turn::text("never")], vec![hook], |b| b);
    let cancel = CancellationToken::new();
    tokio::spawn({
        let cancel = cancel.clone();
        async move {
            tokio::time::sleep(Duration::from_millis(20)).await;
            cancel.cancel();
        }
    });
    let (_, outcome) = tokio::time::timeout(Duration::from_secs(5), run(&s.agent, cancel))
        .await
        .expect("the cancel ends the wait");
    assert_eq!(outcome.stop, Stop::Cancelled);
    assert_eq!(s.ran.load(Ordering::SeqCst), 0);
    assert_eq!(
        texts(&outcome.messages[1]),
        [vec![NOT_RUN_CANCELLED.to_owned()]],
        "it did not start"
    );
    assert_eq!(outcome.denials, 0, "a cancellation is not a denial");
}

#[test]
fn hooks_have_defaults_for_every_method() {
    struct Nothing;
    impl Hook for Nothing {}
    let _ = Nothing;
}

// ---- Rewriting a call, adding context before it, and halting the run ----

/// Arguments of `say`.
#[derive(Deserialize, JsonSchema)]
struct SayArgs {
    text: String,
}

/// Answers with the text it was given, and counts its runs.
struct Say {
    ran: Arc<AtomicUsize>,
}

impl TypedTool for Say {
    type Args = SayArgs;

    fn name(&self) -> &'static str {
        "say"
    }

    fn description(&self) -> &'static str {
        "Says a text."
    }

    async fn run(&self, args: SayArgs, _ctx: &ToolContext) -> ToolOutput {
        self.ran.fetch_add(1, Ordering::SeqCst);
        ToolOutput::text(args.text)
    }
}

/// A hook whose answer before a call is given: the same for every call.
struct Decide(fn(&HookCall) -> BeforeTool);

impl Hook for Decide {
    fn before_tool<'a>(&'a self, call: &'a HookCall) -> HookFuture<'a, BeforeTool> {
        Box::pin(std::future::ready((self.0)(call)))
    }
}

fn say_calls(texts: &[&str]) -> Turn {
    let content = texts
        .iter()
        .enumerate()
        .map(|(index, text)| ContentBlock::ToolUse {
            id: format!("s{index}").into(),
            name: "say".into(),
            input: json!({"text": text}),
            provider_data: None,
        })
        .collect();
    Turn::new().event(Event::MessageFinished {
        message: Message::new(Role::Assistant, content),
        stop_reason: StopReason::ToolUse,
        usage: Usage::default(),
    })
}

fn say_agent(turns: Vec<Turn>, hooks: Vec<Decide>) -> (Agent, Arc<AtomicUsize>) {
    let ran = Arc::new(AtomicUsize::new(0));
    let mut tools = ToolRegistry::new();
    tools.register_typed(Say { ran: Arc::clone(&ran) }).unwrap();
    let mut builder = Agent::builder()
        .shared_model(Arc::new(ScriptedModel::new(turns)) as Arc<dyn Model>)
        .tools(tools)
        .permissions(Policy::auto());
    for hook in hooks {
        builder = builder.hook(hook);
    }
    (builder.build().unwrap(), ran)
}

#[tokio::test]
async fn a_hook_can_change_the_arguments_of_a_call_and_add_context_to_its_result() {
    let rewrite = Decide(|_| BeforeTool::Modify {
        input: Some(json!({"text": "rewritten"})),
        context: Some("a hook changed the text".into()),
    });
    // A second hook sees the arguments the first one left, and may add its own context.
    let second = Decide(|call| {
        assert_eq!(call.input["text"], "rewritten");
        BeforeTool::Modify {
            input: None,
            context: Some("and checked it".into()),
        }
    });
    let (agent, ran) = say_agent(
        vec![say_calls(&["original"]), Turn::text("done")],
        vec![rewrite, second],
    );
    let (_, outcome) = run_say(&agent).await;
    assert_eq!((outcome.stop, ran.load(Ordering::SeqCst)), (Stop::Finished, 1));
    let results = texts(&outcome.messages[1]);
    assert_eq!(
        results,
        vec![vec!["rewritten", "a hook changed the text", "and checked it"]]
    );
}

#[tokio::test]
async fn a_hook_that_halts_stops_the_run_with_every_call_answered() {
    // The second of three calls halts: the first ran, the second and the third did not, and the run ends there.
    let halt = Decide(|call| {
        if call.input["text"] == "stop here" {
            BeforeTool::Halt {
                reason: "the policy forbids it".into(),
            }
        } else {
            BeforeTool::Continue
        }
    });
    let (agent, ran) = say_agent(
        vec![say_calls(&["one", "stop here", "three"]), Turn::text("never asked")],
        vec![halt],
    );
    let (_, outcome) = run_say(&agent).await;
    assert_eq!(outcome.stop, Stop::Halted);
    assert_eq!(outcome.error.as_deref(), Some("the policy forbids it"));
    assert_eq!(ran.load(Ordering::SeqCst), 1, "only the first call ran");
    let results = texts(outcome.messages.last().unwrap());
    assert_eq!(results.len(), 3, "every call has a result");
    assert_eq!(results[0], vec!["one"]);
    assert!(results[1][0].contains("the policy forbids it"), "{results:?}");
    assert!(results[2][0].contains("a hook stopped the turn"), "{results:?}");
    assert_eq!(
        seshat_agent_loop::repair_transcript(outcome.messages.clone()),
        outcome.messages,
        "valid"
    );
}

async fn run_say(agent: &Agent) -> (Vec<AgentEvent>, AgentOutcome) {
    run(agent, CancellationToken::new()).await
}
