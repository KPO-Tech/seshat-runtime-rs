//! A circuit breaker for a provider: after several failures in a row it stops sending requests for a while, and says so at once,
//! instead of making every call wait out its own retries against a provider that is down.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use futures_util::StreamExt as _;
use seshat_core_types::{Error, ErrorKind, Event};

use crate::{CancellationToken, EventStream, Model, ModelRequest};

#[derive(Debug, Default)]
struct State {
    /// Failures in a row that the provider is to blame for.
    failures: u32,
    /// While this is in the future, calls are refused.
    open_until: Option<Instant>,
}

/// The state of one provider's breaker. Cloning gives another handle on the same state, so the breaker outlives the clients built
/// from it: each turn builds its client afresh, the breaker remembers.
///
/// It counts a failure when a call ends in [`ErrorKind::Unavailable`] (the provider is down, overloaded or unreachable), and a
/// success when a message finishes. Anything else (a refused key, a request that is too long, a cancel) is not the provider
/// being down and counts for nothing. After `threshold` failures in a row calls are refused with [`ErrorKind::CircuitOpen`] for
/// `cooldown`; then one call goes through, and its outcome closes the breaker or opens it again.
///
/// ```
/// use std::time::Duration;
/// use seshat_model_api::CircuitBreaker;
///
/// let breaker = CircuitBreaker::new(3, Duration::from_secs(30));
/// assert!(breaker.wait().is_none(), "closed: calls go through");
/// ```
#[derive(Clone, Debug)]
pub struct CircuitBreaker {
    state: Arc<Mutex<State>>,
    threshold: u32,
    cooldown: Duration,
}

impl CircuitBreaker {
    /// A closed breaker that opens after `threshold` failures in a row, for `cooldown`.
    #[must_use]
    pub fn new(threshold: u32, cooldown: Duration) -> Self {
        Self {
            state: Arc::new(Mutex::new(State::default())),
            threshold: threshold.max(1),
            cooldown,
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// How long calls are refused still, or `None` when one may go through.
    #[must_use]
    pub fn wait(&self) -> Option<Duration> {
        let state = self.state();
        state
            .open_until
            .and_then(|until| until.checked_duration_since(Instant::now()))
            .filter(|left| !left.is_zero())
    }

    /// The call went through: the failures stop counting.
    pub fn succeeded(&self) {
        let mut state = self.state();
        state.failures = 0;
        state.open_until = None;
    }

    /// The provider failed: the breaker opens when that was the last straw. A failure after the cooldown (the one call let
    /// through) opens it again at once, since the count has not gone back to zero.
    pub fn failed(&self) {
        let mut state = self.state();
        state.failures = state.failures.saturating_add(1);
        if state.failures >= self.threshold {
            state.open_until = Some(Instant::now() + self.cooldown);
        }
    }

    /// `model`, with calls refused while the breaker is open and its outcomes counted.
    #[must_use]
    pub fn guard(&self, model: Arc<dyn Model>) -> Arc<dyn Model> {
        Arc::new(Guarded {
            inner: model,
            breaker: self.clone(),
        })
    }
}

struct Guarded {
    inner: Arc<dyn Model>,
    breaker: CircuitBreaker,
}

impl Model for Guarded {
    fn stream(&self, request: &ModelRequest, cancel: CancellationToken) -> EventStream {
        if let Some(left) = self.breaker.wait() {
            let error = Error::new(
                ErrorKind::CircuitOpen,
                format!(
                    "the provider failed several times in a row, so calls to it are paused for another {} s",
                    left.as_secs().max(1)
                ),
            );
            return Box::pin(futures_util::stream::iter([Err(error)]));
        }
        let breaker = self.breaker.clone();
        Box::pin(self.inner.stream(request, cancel).inspect(move |item| match item {
            Ok(Event::MessageFinished { .. }) => breaker.succeeded(),
            Err(error) if error.kind() == ErrorKind::Unavailable => breaker.failed(),
            _ => {}
        }))
    }
}
