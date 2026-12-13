//! The stand-ins of `seshat-core-human`: a script, a channel, nobody.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use seshat_core_human::{
    Answer, ApprovalAsk, Ask, Decision, Human, Question, QuestionOption, Reply, ScriptedHuman, Unattended,
    human_channel,
};
use seshat_core_types::ToolUseId;

fn question() -> Ask {
    Ask::Questions(vec![Question::new(
        "Target",
        "Which target first?",
        vec![
            QuestionOption::new("Linux", "servers"),
            QuestionOption::new("Windows", "desktops"),
        ],
    )])
}

fn approval() -> Ask {
    Ask::Approval(ApprovalAsk::new(
        ToolUseId::new("call-1"),
        "bash",
        json!({"command": "ls"}),
        "it runs a command",
    ))
}

#[tokio::test]
async fn a_scripted_person_answers_in_order_and_records_what_was_asked() {
    let person = ScriptedHuman::new([
        Answer::Replies(vec![Reply::selected(["Linux"])]),
        Answer::Decision(Decision::Once),
    ]);
    assert_eq!(
        person.ask(&question()).await,
        Answer::Replies(vec![Reply::selected(["Linux"])])
    );
    assert_eq!(person.ask(&approval()).await, Answer::Decision(Decision::Once));
    assert_eq!(
        person.ask(&question()).await,
        Answer::Cancelled,
        "out of answers: the person does not answer"
    );
    assert_eq!(person.asks(), vec![question(), approval(), question()]);
}

#[tokio::test]
async fn nobody_answers_nothing() {
    assert_eq!(Unattended.ask(&question()).await, Answer::Cancelled);
    assert_eq!(Unattended.ask(&approval()).await, Answer::Cancelled);
}

#[tokio::test]
async fn the_host_answers_through_the_channel() {
    let (human, mut pending) = human_channel(4);
    let human = Arc::new(human);
    let asker = tokio::spawn({
        let human = Arc::clone(&human);
        async move { human.ask(&question()).await }
    });
    let waiting = pending.recv().await.unwrap();
    assert_eq!(waiting.ask(), &question());
    waiting.answer(Answer::Replies(vec![Reply::custom("macOS, as a first target")]));
    assert_eq!(
        asker.await.unwrap(),
        Answer::Replies(vec![Reply::custom("macOS, as a first target")])
    );
}

#[tokio::test]
async fn an_ask_dropped_without_an_answer_or_cancelled_is_cancelled() {
    let (human, mut pending) = human_channel(4);
    let human = Arc::new(human);
    let first = tokio::spawn({
        let human = Arc::clone(&human);
        async move { human.ask(&question()).await }
    });
    drop(pending.recv().await.unwrap());
    assert_eq!(
        first.await.unwrap(),
        Answer::Cancelled,
        "dropped: the person did not answer"
    );
    let second = tokio::spawn({
        let human = Arc::clone(&human);
        async move { human.ask(&approval()).await }
    });
    pending.recv().await.unwrap().cancel();
    assert_eq!(second.await.unwrap(), Answer::Cancelled);
}

#[tokio::test]
async fn with_no_interface_left_every_ask_is_cancelled() {
    let (human, pending) = human_channel(1);
    drop(pending);
    assert_eq!(human.ask(&question()).await, Answer::Cancelled, "the interface is gone");
}

#[tokio::test]
async fn an_ask_is_not_answered_by_the_wrong_waiter_when_two_are_pending() {
    let (human, mut pending) = human_channel(4);
    let human = Arc::new(human);
    let a = tokio::spawn({
        let human = Arc::clone(&human);
        async move { human.ask(&question()).await }
    });
    let b = tokio::spawn({
        let human = Arc::clone(&human);
        async move { human.ask(&approval()).await }
    });
    // Whichever arrives first, each is answered according to what it asked.
    for _ in 0..2 {
        let waiting = tokio::time::timeout(Duration::from_secs(5), pending.recv())
            .await
            .unwrap()
            .unwrap();
        let answer = match waiting.ask() {
            Ask::Questions(_) => Answer::Replies(vec![Reply::selected(["Windows"])]),
            _ => Answer::Decision(Decision::deny("no")),
        };
        waiting.answer(answer);
    }
    assert_eq!(a.await.unwrap(), Answer::Replies(vec![Reply::selected(["Windows"])]));
    assert_eq!(b.await.unwrap(), Answer::Decision(Decision::deny("no")));
}
