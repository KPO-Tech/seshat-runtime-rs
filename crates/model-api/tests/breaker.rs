//! The circuit breaker: it opens after repeated failures of the provider, says so at once, and lets one call through later.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;
use seshat_core_types::{ErrorKind, Event, Message};
use seshat_model_api::{CancellationToken, CircuitBreaker, Model, ModelRequest, ScriptedModel, Turn};

/// The kind of error a call ends in, or `None` when its message finished.
async fn outcome(model: &Arc<dyn Model>) -> Option<ErrorKind> {
    let mut stream = model.stream(&ModelRequest::new(vec![Message::user("hi")]), CancellationToken::new());
    while let Some(item) = stream.next().await {
        match item {
            Err(error) => return Some(error.kind()),
            Ok(Event::MessageFinished { .. }) => return None,
            Ok(_) => {}
        }
    }
    None
}

fn down() -> Turn {
    Turn::new().error(ErrorKind::Unavailable, "overloaded")
}

#[tokio::test]
async fn three_failures_in_a_row_open_the_breaker_and_the_provider_is_not_called_while_it_is_open() {
    let scripted = Arc::new(ScriptedModel::new([down(), down(), down(), Turn::text("never asked")]));
    let breaker = CircuitBreaker::new(3, Duration::from_mins(1));
    let model = breaker.guard(Arc::clone(&scripted) as Arc<dyn Model>);
    for _ in 0..3 {
        assert_eq!(outcome(&model).await, Some(ErrorKind::Unavailable));
    }
    assert!(breaker.wait().is_some());
    // Open: refused at once, with a kind of its own, and the provider is not asked.
    assert_eq!(outcome(&model).await, Some(ErrorKind::CircuitOpen));
    assert_eq!(
        scripted.remaining(),
        1,
        "the call that was refused never reached the provider"
    );
}

#[tokio::test]
async fn a_success_resets_the_count_and_failures_that_are_not_the_providers_do_not_count() {
    let scripted = Arc::new(ScriptedModel::new([
        down(),
        down(),
        Turn::text("fine"),
        down(),
        down(),
        Turn::new().error(ErrorKind::Auth, "bad key"),
        Turn::new().error(ErrorKind::ContextTooLong, "too long"),
        down(),
    ]));
    let breaker = CircuitBreaker::new(3, Duration::from_mins(1));
    let model = breaker.guard(scripted as Arc<dyn Model>);
    for expected in [
        Some(ErrorKind::Unavailable),
        Some(ErrorKind::Unavailable),
        None, // the success: the count starts again
        Some(ErrorKind::Unavailable),
        Some(ErrorKind::Unavailable),
        Some(ErrorKind::Auth), // not the provider being down
        Some(ErrorKind::ContextTooLong),
    ] {
        assert_eq!(outcome(&model).await, expected);
        assert!(breaker.wait().is_none(), "two failures in a row are not enough");
    }
    assert_eq!(outcome(&model).await, Some(ErrorKind::Unavailable));
    assert!(breaker.wait().is_some(), "the third in a row opens it");
}

#[tokio::test]
async fn after_the_cooldown_one_call_goes_through_and_its_outcome_closes_or_reopens_the_breaker() {
    let scripted = Arc::new(ScriptedModel::new([
        down(),
        down(),
        Turn::text("back"),
        down(),
        down(),
        down(),
    ]));
    let breaker = CircuitBreaker::new(2, Duration::from_millis(40));
    let model = breaker.guard(Arc::clone(&scripted) as Arc<dyn Model>);
    assert_eq!(outcome(&model).await, Some(ErrorKind::Unavailable));
    assert_eq!(outcome(&model).await, Some(ErrorKind::Unavailable));
    assert_eq!(outcome(&model).await, Some(ErrorKind::CircuitOpen));
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert_eq!(outcome(&model).await, None, "the call let through worked: closed");
    assert!(breaker.wait().is_none());
    // Failing again takes the full count; one failure after a recovery is not enough.
    assert_eq!(outcome(&model).await, Some(ErrorKind::Unavailable));
    assert!(breaker.wait().is_none());
    // Half open: a failure of the call let through opens it at once.
    assert_eq!(outcome(&model).await, Some(ErrorKind::Unavailable));
    assert!(breaker.wait().is_some());
}

#[tokio::test]
async fn the_state_is_shared_by_every_client_built_from_the_breaker() {
    let breaker = CircuitBreaker::new(1, Duration::from_mins(1));
    let first = breaker.guard(Arc::new(ScriptedModel::new([down()])) as Arc<dyn Model>);
    let second = breaker.guard(Arc::new(ScriptedModel::new([Turn::text("unused")])) as Arc<dyn Model>);
    assert_eq!(outcome(&first).await, Some(ErrorKind::Unavailable));
    assert_eq!(
        outcome(&second).await,
        Some(ErrorKind::CircuitOpen),
        "a client of the next turn is held by what the last one learned"
    );
}
