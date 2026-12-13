//! The person at the other end of a run: the model's questions and the approvals go to one `Human`.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use futures_util::StreamExt;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use seshat_agent_loop::approval::{Approval, ScriptedApprover};
use seshat_agent_loop::permissions::Policy;
use seshat_agent_loop::{Agent, AgentEvent, AgentOutcome, Stop};
use seshat_agent_tools::{ToolContext, ToolOutput, ToolRegistry, TypedTool};
use seshat_core_human::{Answer, Ask, Decision, Human, Reply, ScriptedHuman, Unattended, human_channel};
use seshat_core_types::{ContentBlock, Event, Message, Role, StopReason, ToolResultContent, Usage};
use seshat_model_api::{CancellationToken, ScriptedModel, Turn};
use seshat_tools_work::ask::{AskUserQuestion, NAME};

/// Arguments of `change`.
#[derive(Deserialize, JsonSchema)]
struct Args {
    /// What the call is about.
    path: Option<String>,
}

/// A tool that changes something and counts its runs.
struct Change(Arc<AtomicUsize>);

impl TypedTool for Change {
    type Args = Args;

    fn name(&self) -> &'static str {
        "change"
    }

    fn description(&self) -> &'static str {
        "Changes."
    }

    async fn run(&self, args: Args, _ctx: &ToolContext) -> ToolOutput {
        self.0.fetch_add(1, Ordering::SeqCst);
        ToolOutput::text(format!("changed {}", args.path.unwrap_or_default()))
    }
}

fn call(name: &str, input: Value) -> Turn {
    Turn::new().event(Event::MessageFinished {
        message: Message::new(
            Role::Assistant,
            vec![ContentBlock::ToolUse {
                id: "c0".into(),
                name: name.to_owned(),
                input,
                provider_data: None,
            }],
        ),
        stop_reason: StopReason::ToolUse,
        usage: Usage::default(),
    })
}

fn question() -> Value {
    json!({"questions": [{
        "question": "Which target first?",
        "header": "Target",
        "options": [{"label": "Linux", "description": "servers"}, {"label": "Windows", "description": "desktops"}]
    }]})
}

fn agent(turns: Vec<Turn>, human: Option<Arc<dyn Human>>) -> (Agent, Arc<AtomicUsize>, Arc<ScriptedModel>) {
    let ran = Arc::new(AtomicUsize::new(0));
    let mut tools = ToolRegistry::new();
    tools.register_typed(AskUserQuestion).unwrap();
    tools.register_typed(Change(Arc::clone(&ran))).unwrap();
    let model = Arc::new(ScriptedModel::new(turns));
    let mut builder = Agent::builder()
        .shared_model(Arc::clone(&model) as _)
        .tools(tools)
        .permissions(Policy::default());
    if let Some(human) = human {
        builder = builder.shared_human(human);
    }
    (builder.build().unwrap(), ran, model)
}

async fn run(agent: &Agent, cancel: CancellationToken) -> AgentOutcome {
    let mut stream = agent.stream(vec![Message::user("go")], cancel);
    while let Some(event) = stream.next().await {
        if let AgentEvent::Done(outcome) = event.unwrap() {
            return outcome;
        }
    }
    panic!("no Done");
}

/// What the tool results of a message say.
fn results(message: &Message) -> Vec<(String, bool)> {
    message
        .tool_results()
        .map(|result| {
            let text = result
                .content
                .iter()
                .filter_map(|part| match part {
                    ToolResultContent::Text { text } => Some(text.as_str()),
                    _ => None,
                })
                .collect();
            (text, result.is_error)
        })
        .collect()
}

#[tokio::test]
async fn a_scripted_model_asks_a_question_and_gets_the_answer() {
    let person = Arc::new(ScriptedHuman::new([Answer::Replies(vec![Reply::selected([
        "Windows",
    ])])]));
    let (agent, _, model) = agent(
        vec![call(NAME, question()), Turn::text("Windows it is.")],
        Some(Arc::clone(&person) as Arc<dyn Human>),
    );
    let outcome = run(&agent, CancellationToken::new()).await;
    assert_eq!(outcome.stop, Stop::Finished);
    let answered = results(&outcome.messages[1]);
    assert_eq!(answered.len(), 1);
    assert!(!answered[0].1, "an answered question is not an error");
    assert!(
        answered[0].0.contains("Q: Which target first?\nA: Windows"),
        "{}",
        answered[0].0
    );
    assert_eq!(person.asks().len(), 1, "the person was asked once");
    assert_eq!(model.requests().len(), 2, "the model saw the answer on its next turn");
    let seen = serde_json::to_string(&model.requests()[1].messages).unwrap();
    assert!(
        seen.contains("User answered your questions"),
        "the answer is in what the model was sent"
    );
}

#[tokio::test]
async fn a_question_the_person_does_not_answer_ends_cleanly_and_the_model_goes_on() {
    let person = Arc::new(ScriptedHuman::new([Answer::Cancelled]));
    let (agent, _, _) = agent(
        vec![call(NAME, question()), Turn::text("I will assume Linux.")],
        Some(person),
    );
    let outcome = run(&agent, CancellationToken::new()).await;
    assert_eq!(outcome.stop, Stop::Finished, "a refused question does not end the run");
    let told = results(&outcome.messages[1]);
    assert!(told[0].1 && told[0].0.contains("did not answer"), "{told:?}");
}

#[tokio::test]
async fn an_unattended_run_tells_the_model_nobody_is_there() {
    let (agent, _, _) = agent(
        vec![call(NAME, question()), Turn::text("on my own")],
        Some(Arc::new(Unattended)),
    );
    let told = results(&run(&agent, CancellationToken::new()).await.messages[1]);
    assert!(told[0].1 && told[0].0.contains("did not answer"), "{told:?}");
}

#[tokio::test]
async fn a_run_with_no_human_tells_the_model_there_is_no_one_to_ask() {
    let (agent, _, _) = agent(vec![call(NAME, question()), Turn::text("on my own")], None);
    let told = results(&run(&agent, CancellationToken::new()).await.messages[1]);
    assert!(told[0].1 && told[0].0.contains("no one to ask"), "{told:?}");
}

#[tokio::test]
async fn cancelling_the_run_stops_waiting_for_the_person() {
    let (human, mut pending) = human_channel(1);
    let (agent, _, _) = agent(
        vec![call(NAME, question()), Turn::text("never reached")],
        Some(Arc::new(human)),
    );
    let cancel = CancellationToken::new();
    let running = tokio::spawn({
        let cancel = cancel.clone();
        async move { run(&agent, cancel).await }
    });
    let waiting = tokio::time::timeout(Duration::from_secs(5), pending.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(waiting.ask(), Ask::Questions(_)));
    cancel.cancel();
    let outcome = tokio::time::timeout(Duration::from_secs(5), running)
        .await
        .expect("the run ends")
        .unwrap();
    assert_ne!(outcome.stop, Stop::Finished, "a cancelled run is not a finished one");
}

#[tokio::test]
async fn approvals_go_to_the_same_person_when_no_approver_is_set() {
    let person = Arc::new(ScriptedHuman::new([
        Answer::Decision(Decision::Once),
        Answer::Decision(Decision::deny("not now")),
    ]));
    let (agent, ran, _) = agent(
        vec![
            call("change", json!({"path": "a.txt"})),
            call("change", json!({"path": "b.txt"})),
            Turn::text("done"),
        ],
        Some(Arc::clone(&person) as Arc<dyn Human>),
    );
    let outcome = run(&agent, CancellationToken::new()).await;
    assert_eq!(
        ran.load(Ordering::SeqCst),
        1,
        "the first call was approved, the second denied"
    );
    assert_eq!(results(&outcome.messages[1]), [("changed a.txt".to_owned(), false)]);
    let denied = results(&outcome.messages[3]);
    assert!(denied[0].1 && denied[0].0.contains("not now"), "{denied:?}");
    let asks = person.asks();
    assert_eq!(asks.len(), 2);
    let Ask::Approval(first) = &asks[0] else {
        panic!("an approval ask")
    };
    assert_eq!(
        (first.tool.as_str(), &first.input),
        ("change", &json!({"path": "a.txt"}))
    );
    assert_eq!(first.reason, "the mode asks before tools that change things");
}

#[tokio::test]
async fn a_person_who_does_not_answer_an_approval_denies_the_call() {
    let (agent, ran, _) = agent(
        vec![call("change", json!({"path": "a.txt"})), Turn::text("done")],
        Some(Arc::new(Unattended)),
    );
    let outcome = run(&agent, CancellationToken::new()).await;
    assert_eq!(ran.load(Ordering::SeqCst), 0);
    assert!(results(&outcome.messages[1])[0].1, "the call was refused, not run");
}

#[tokio::test]
async fn an_explicit_approver_wins_over_the_human_for_approvals_and_the_human_still_gets_questions() {
    let person = Arc::new(ScriptedHuman::new([Answer::Replies(vec![Reply::selected(["Linux"])])]));
    let approver = Arc::new(ScriptedApprover::new([Approval::Once]));
    let ran = Arc::new(AtomicUsize::new(0));
    let mut tools = ToolRegistry::new();
    tools.register_typed(AskUserQuestion).unwrap();
    tools.register_typed(Change(Arc::clone(&ran))).unwrap();
    let agent = Agent::builder()
        .model(ScriptedModel::new(vec![
            call("change", json!({"path": "a.txt"})),
            call(NAME, question()),
            Turn::text("done"),
        ]))
        .tools(tools)
        .shared_approver(Arc::clone(&approver) as _)
        .shared_human(Arc::clone(&person) as _)
        .build()
        .unwrap();
    let outcome = run(&agent, CancellationToken::new()).await;
    assert_eq!(outcome.stop, Stop::Finished);
    assert_eq!(ran.load(Ordering::SeqCst), 1);
    assert_eq!(approver.requests().len(), 1, "the approval went to the approver");
    assert_eq!(person.asks().len(), 1, "and the question to the human");
    assert!(matches!(person.asks()[0], Ask::Questions(_)));
}
