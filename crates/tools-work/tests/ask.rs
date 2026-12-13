//! `ask_user_question` through the registry, as a model calls it, with a scripted person.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use seshat_agent_tools::{CancellationToken, ToolContext, ToolOutput, ToolRegistry};
use seshat_core_human::{Answer, Ask, Human, Reply, ScriptedHuman, human_channel};
use seshat_tools_work::ask::{AskUserQuestion, NAME};

fn registry() -> ToolRegistry {
    let mut registry = ToolRegistry::new();
    registry.register_typed(AskUserQuestion).unwrap();
    registry
}

fn context(human: Option<Arc<dyn Human>>, cancel: CancellationToken) -> ToolContext {
    let ctx = ToolContext::new(".", cancel);
    match human {
        Some(human) => ctx.with_extension(human),
        None => ctx,
    }
}

async fn call(human: Option<Arc<dyn Human>>, input: Value) -> ToolOutput {
    registry()
        .call(NAME, input, &context(human, CancellationToken::new()))
        .await
}

fn one_question() -> Value {
    json!({"questions": [{
        "question": "Which target first?",
        "header": "Target",
        "options": [
            {"label": "Linux (Recommended)", "description": "servers", "preview": "make linux"},
            {"label": "Windows", "description": "desktops"}
        ]
    }]})
}

fn person(answers: impl IntoIterator<Item = Answer>) -> (Arc<ScriptedHuman>, Option<Arc<dyn Human>>) {
    let scripted = Arc::new(ScriptedHuman::new(answers));
    (Arc::clone(&scripted), Some(scripted as Arc<dyn Human>))
}

#[tokio::test]
async fn the_tool_has_the_go_contract_and_asks_nothing_that_changes_anything() {
    let registry = registry();
    assert!(
        registry.is_read_only(NAME),
        "asking changes nothing, so it needs no approval"
    );
    let spec = registry.specs().iter().find(|s| s.name == NAME).unwrap();
    let schema = spec.input_schema.to_string();
    assert!(
        schema.contains("multiSelect"),
        "the Go spelling, which the frontend reads: {schema}"
    );
    assert!(schema.contains("questions") && schema.contains("options") && schema.contains("preview"));
    assert!(spec.description.contains("not for narration"));
}

#[tokio::test]
async fn a_question_is_asked_and_the_answer_comes_back_as_text_with_the_preview() {
    let (scripted, human) = person([Answer::Replies(vec![Reply::selected(["Linux (Recommended)"])])]);
    let output = call(human, one_question()).await;
    assert!(!output.is_error, "{}", output.text_content());
    let text = output.text_content();
    assert!(text.starts_with("User answered your questions:"), "{text}");
    assert!(
        text.contains("Q: Which target first?\nA: Linux (Recommended)\nPreview: make linux"),
        "{text}"
    );
    let asked = scripted.asks();
    let Ask::Questions(questions) = &asked[0] else {
        panic!("one ask of questions")
    };
    assert_eq!(questions[0].header, "Target");
    assert_eq!(questions[0].options[0].preview.as_deref(), Some("make linux"));
    assert!(!questions[0].multi_select);
}

#[tokio::test]
async fn several_questions_are_asked_together_and_answered_in_order() {
    let (_, human) = person([Answer::Replies(vec![
        Reply::selected(["Windows"]),
        Reply::selected(["b", "a"]),
        Reply::custom("something else entirely"),
    ])]);
    let input = json!({"questions": [
        {"question": "Target?", "header": "T", "options": [{"label": "Linux"}, {"label": "Windows"}]},
        {"question": "Features?", "header": "F", "multiSelect": true, "options": [{"label": "a"}, {"label": "b"}, {"label": "c"}]},
        {"question": "Anything else?", "header": "X", "options": [{"label": "no"}, {"label": "yes"}]}
    ]});
    let text = call(human, input).await.text_content();
    assert!(text.contains("Q: Target?\nA: Windows\n"), "{text}");
    assert!(
        text.contains("Q: Features?\nA: a, b\n"),
        "a multi-select lists the picks, sorted: {text}"
    );
    assert!(
        text.contains("Q: Anything else?\nA: something else entirely\n"),
        "the person's own words: {text}"
    );
}

#[tokio::test]
async fn a_pick_that_is_not_an_option_is_kept_and_a_single_choice_keeps_the_first_pick() {
    let (_, human) = person([Answer::Replies(vec![
        Reply::selected(["Mac"]),
        Reply::selected(["Linux", "Windows"]),
    ])]);
    let input = json!({"questions": [
        {"question": "Target?", "header": "T", "options": [{"label": "Linux"}, {"label": "Windows"}]},
        {"question": "Again?", "header": "T", "options": [{"label": "Linux"}, {"label": "Windows"}]}
    ]});
    let text = call(human, input).await.text_content();
    assert!(text.contains("A: Mac\n"), "{text}");
    assert!(
        text.contains("Q: Again?\nA: Linux\n") && !text.contains("Linux, Windows"),
        "{text}"
    );
}

#[tokio::test]
async fn choices_and_own_words_together_and_no_answer_at_all_are_told() {
    let mut both = Reply::selected(["Linux"]);
    both.custom = Some("but only on arm".to_owned());
    let (_, human) = person([Answer::Replies(vec![both, Reply::default()])]);
    let input = json!({"questions": [
        {"question": "Target?", "header": "T", "options": [{"label": "Linux"}, {"label": "Windows"}]},
        {"question": "Skipped?", "header": "S", "options": [{"label": "yes"}, {"label": "no"}]}
    ]});
    let text = call(human, input).await.text_content();
    assert!(
        text.contains("A: Linux; and in their own words: but only on arm"),
        "{text}"
    );
    assert!(text.contains("Q: Skipped?\nA: (no answer)"), "{text}");
}

#[tokio::test]
async fn a_bad_call_is_an_error_the_model_can_read_and_the_person_is_not_disturbed() {
    let bad = |questions: Value| json!({ "questions": questions });
    let option = |label: &str| json!({"label": label});
    let many: Vec<Value> = (0..5)
        .map(|n| json!({"question": format!("q{n}?"), "options": [option("a"), option("b")]}))
        .collect();
    let too_many_options: Vec<Value> = (0..11).map(|n| option(&format!("o{n}"))).collect();
    let cases = [
        (bad(json!([])), "at least one question"),
        (bad(json!(many)), "at most 4"),
        (
            bad(json!([{"question": "  ", "options": [option("a"), option("b")]}])),
            "needs its text",
        ),
        (
            bad(
                json!([{"question": "q?", "options": [option("a"), option("b")]}, {"question": "q?", "options": [option("a"), option("b")]}]),
            ),
            "asked twice",
        ),
        (
            bad(json!([{"question": "q?", "options": [option("a")]}])),
            "at least 2 options",
        ),
        (
            bad(json!([{"question": "q?", "options": too_many_options}])),
            "more than 10 options",
        ),
        (
            bad(json!([{"question": "q?", "options": [option("a"), option("a")]}])),
            "`a` twice",
        ),
        (
            bad(json!([{"question": "q?", "options": [option("a"), option(" ")]}])),
            "no label",
        ),
    ];
    for (input, expected) in cases {
        let (scripted, human) = person([Answer::Replies(vec![])]);
        let output = call(human, input).await;
        assert!(
            output.is_error && output.text_content().contains(expected),
            "{expected}: {}",
            output.text_content()
        );
        assert!(
            scripted.asks().is_empty(),
            "a call that is wrong is refused before it reaches the person"
        );
    }
    let not_json = call(None, json!({"questions": "what"})).await;
    assert!(
        not_json.is_error,
        "arguments that do not decode are an error result too"
    );
}

#[tokio::test]
async fn with_no_one_to_ask_the_model_is_told_so() {
    let output = call(None, one_question()).await;
    assert!(
        output.is_error && output.text_content().contains("no one to ask"),
        "{}",
        output.text_content()
    );
}

#[tokio::test]
async fn a_person_who_does_not_answer_ends_cleanly() {
    let (_, human) = person([Answer::Cancelled]);
    let output = call(human, one_question()).await;
    assert!(
        output.is_error && output.text_content().contains("did not answer"),
        "{}",
        output.text_content()
    );
    let (_, wrong) = person([Answer::Replies(vec![Reply::custom("x"), Reply::custom("y")])]);
    let mismatch = call(wrong, one_question()).await;
    assert!(
        mismatch.is_error && mismatch.text_content().contains("do not match"),
        "{}",
        mismatch.text_content()
    );
}

#[tokio::test]
async fn questions_passed_on_for_later_tell_the_model_how_the_answer_will_come() {
    let (_, human) = person([Answer::Later {
        note: "Passed to the person; the answer comes as a message.".into(),
    }]);
    let output = call(human, one_question()).await;
    assert!(!output.is_error, "{}", output.text_content());
    assert_eq!(
        output.text_content(),
        "Passed to the person; the answer comes as a message."
    );
}

#[tokio::test]
async fn a_cancelled_run_stops_waiting_for_the_person() {
    let (human, mut pending) = human_channel(1);
    let cancel = CancellationToken::new();
    let call = tokio::spawn({
        let ctx = context(Some(Arc::new(human)), cancel.clone());
        async move { registry().call(NAME, one_question(), &ctx).await }
    });
    // The question reaches the host, which does not answer; the run is cancelled.
    let waiting = tokio::time::timeout(Duration::from_secs(5), pending.recv())
        .await
        .unwrap()
        .unwrap();
    cancel.cancel();
    let output = tokio::time::timeout(Duration::from_secs(5), call)
        .await
        .expect("the call returns")
        .unwrap();
    assert!(
        output.is_error && output.text_content().contains("cancelled"),
        "{}",
        output.text_content()
    );
    drop(waiting);
}
