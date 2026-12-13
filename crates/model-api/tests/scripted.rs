//! The scripted model: what it plays, how it stops, and what `complete` makes of it.
//!
//! Time is paused (`start_paused`), so scripted delays take no real time and the order of events is deterministic.

use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;
use serde_json::json;
use seshat_core_types::{ContentBlock, ErrorKind, Event, Message, StopReason, ToolSpec};
use seshat_model_api::{CancellationToken, EventStream, Model, ModelRequest, ScriptedModel, Turn, complete};

fn request(text: &str) -> ModelRequest {
    ModelRequest::new(vec![Message::user(text)])
}

/// Drains a stream: the events before it ended, and the error that ended it, if any.
async fn drain(mut stream: EventStream) -> (Vec<Event>, Option<seshat_core_types::Error>) {
    let mut events = Vec::new();
    while let Some(item) = stream.next().await {
        match item {
            Ok(event) => events.push(event),
            Err(error) => {
                assert!(stream.next().await.is_none(), "the stream must end after an error");
                return (events, Some(error));
            }
        }
    }
    (events, None)
}

#[tokio::test(start_paused = true)]
async fn plays_turns_in_order_and_records_requests() {
    let model = ScriptedModel::new([Turn::text("first"), Turn::text("second")]);
    let first = complete(&model, &request("a"), CancellationToken::new()).await.unwrap();
    let second = complete(&model, &request("b"), CancellationToken::new()).await.unwrap();

    assert_eq!(first.message, Message::assistant("first"));
    assert_eq!(first.stop_reason, StopReason::EndTurn);
    assert_eq!(second.message.text(), "second");
    assert_eq!(model.remaining(), 0);
    assert_eq!(model.requests(), [request("a"), request("b")]);
}

#[tokio::test(start_paused = true)]
async fn text_turn_events() {
    let model = ScriptedModel::new([Turn::text("Hi")]);
    let (events, error) = drain(model.stream(&request("hello"), CancellationToken::new())).await;
    assert!(error.is_none());
    assert_eq!(events.len(), 2);
    assert_eq!(events[0], Event::TextDelta { text: "Hi".into() });
    assert!(matches!(
        &events[1],
        Event::MessageFinished {
            stop_reason: StopReason::EndTurn,
            ..
        }
    ));
}

#[tokio::test(start_paused = true)]
async fn tool_call_turn_events_and_message() {
    let model = ScriptedModel::new([Turn::tool_call("call_1", "read_file", json!({"path": "a"}))]);
    let (events, error) = drain(model.stream(&request("read a"), CancellationToken::new())).await;
    assert!(error.is_none());
    assert_eq!(
        events[..3],
        [
            Event::ToolCallStarted {
                id: "call_1".into(),
                name: "read_file".into()
            },
            Event::ToolCallInputDelta {
                id: "call_1".into(),
                json: r#"{"path":"a"}"#.into()
            },
            Event::ToolCallReady {
                id: "call_1".into(),
                name: "read_file".into(),
                input: json!({"path": "a"})
            },
        ]
    );
    let Event::MessageFinished {
        message, stop_reason, ..
    } = &events[3]
    else {
        panic!("expected a finished message, got {:?}", events[3]);
    };
    assert_eq!(*stop_reason, StopReason::ToolUse);
    let uses: Vec<_> = message.tool_uses().collect();
    assert_eq!(uses.len(), 1);
    assert_eq!(uses[0].name, "read_file");
    assert_eq!(uses[0].input, &json!({"path": "a"}));
}

#[tokio::test(start_paused = true)]
async fn error_mid_stream_ends_it() {
    let turn = Turn::new()
        .event(Event::TextDelta { text: "partial".into() })
        .error(ErrorKind::Provider, "connection reset")
        .event(Event::TextDelta {
            text: "never sent".into(),
        });
    let model = ScriptedModel::new([turn]);
    let (events, error) = drain(model.stream(&request("x"), CancellationToken::new())).await;

    assert_eq!(events, [Event::TextDelta { text: "partial".into() }]);
    let error = error.unwrap();
    assert_eq!(error.kind(), ErrorKind::Provider);
    assert_eq!(error.message(), "connection reset");
}

#[tokio::test(start_paused = true)]
async fn cancellation_mid_stream_interrupts_a_delay() {
    let turn = Turn::new()
        .event(Event::TextDelta { text: "before".into() })
        .delay(Duration::from_mins(1))
        .event(Event::TextDelta { text: "after".into() });
    let model = ScriptedModel::new([turn]);
    let cancel = CancellationToken::new();
    let mut stream = model.stream(&request("x"), cancel.clone());

    assert_eq!(
        stream.next().await.unwrap().unwrap(),
        Event::TextDelta { text: "before".into() }
    );
    let canceller = tokio::spawn({
        let cancel = cancel.clone();
        async move {
            tokio::time::sleep(Duration::from_secs(1)).await;
            cancel.cancel();
        }
    });
    let started = tokio::time::Instant::now();
    let error = stream.next().await.unwrap().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Cancelled);
    assert!(
        started.elapsed() < Duration::from_mins(1),
        "the delay must not run to its end"
    );
    assert!(stream.next().await.is_none());
    canceller.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn cancellation_before_start_yields_only_cancelled() {
    let model = ScriptedModel::new([Turn::text("unused")]);
    let cancel = CancellationToken::new();
    cancel.cancel();
    let (events, error) = drain(model.stream(&request("x"), cancel)).await;
    assert!(events.is_empty());
    assert_eq!(error.unwrap().kind(), ErrorKind::Cancelled);
}

#[tokio::test(start_paused = true)]
async fn delays_wait_in_tokio_time() {
    let turn = Turn::new()
        .delay(Duration::from_secs(5))
        .event(Event::TextDelta { text: "late".into() });
    let model = ScriptedModel::new([turn]);
    let started = tokio::time::Instant::now();
    let (events, error) = drain(model.stream(&request("x"), CancellationToken::new())).await;
    assert!(error.is_none());
    assert_eq!(events.len(), 1);
    assert_eq!(started.elapsed(), Duration::from_secs(5));
}

#[tokio::test(start_paused = true)]
async fn exhausted_script_is_an_error() {
    let model = ScriptedModel::new([]);
    let error = complete(&model, &request("x"), CancellationToken::new())
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidInput);
    assert_eq!(
        model.requests().len(),
        1,
        "the request is recorded even when no turn is left"
    );
}

#[tokio::test(start_paused = true)]
async fn complete_without_finished_message_is_a_provider_error() {
    let model = ScriptedModel::new([Turn::new().event(Event::TextDelta { text: "cut".into() })]);
    let error = complete(&model, &request("x"), CancellationToken::new())
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Provider);
}

#[tokio::test(start_paused = true)]
async fn usable_as_a_shared_trait_object() {
    let model: Arc<dyn Model> = Arc::new(ScriptedModel::new([Turn::text("one"), Turn::text("two")]));
    let tools = vec![ToolSpec::new("list", "List a folder.", json!({"type": "object"}))];
    let request = request("x").with_system("Be brief.").with_tools(tools);

    // The stream owns nothing of the request: it can be moved to another task.
    let stream = model.stream(&request, CancellationToken::new());
    drop(request);
    let (events, _) = tokio::spawn(drain(stream)).await.unwrap();
    assert_eq!(events.len(), 2);

    let other = Arc::clone(&model);
    let answer = complete(other.as_ref(), &ModelRequest::new(vec![]), CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(answer.message.content, [ContentBlock::text("two")]);
}
