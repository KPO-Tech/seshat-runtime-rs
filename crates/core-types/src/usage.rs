//! Token counts of model calls, and why a call stopped.

use std::ops::{Add, AddAssign};

use serde::{Deserialize, Serialize};

/// Tokens used by one or more model calls.
///
/// The three input classes are disjoint: `input_tokens` is uncached input only, cache reads and cache writes are
/// counted apart. Sums saturate at `u64::MAX` rather than overflow, so a malformed provider count cannot wrap.
///
/// ```
/// use seshat_core_types::Usage;
///
/// let mut run = Usage::default();
/// run += Usage { input_tokens: 100, output_tokens: 20, cache_read_tokens: 900, cache_write_tokens: 0 };
/// run += Usage { input_tokens: 30, output_tokens: 10, ..Usage::default() };
/// assert_eq!(run.total_input_tokens(), 1030);
/// assert_eq!(run.total_tokens(), 1060);
/// ```
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Usage {
    /// Input tokens that were not read from or written to the prompt cache.
    pub input_tokens: u64,
    /// Generated tokens, reasoning included.
    pub output_tokens: u64,
    /// Input tokens read from the prompt cache.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub cache_read_tokens: u64,
    /// Input tokens written to the prompt cache.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub cache_write_tokens: u64,
}

// serde's `skip_serializing_if` passes a reference.
#[allow(clippy::trivially_copy_pass_by_ref)]
fn is_zero(value: &u64) -> bool {
    *value == 0
}

impl Usage {
    /// All input processed: uncached, cache reads and cache writes.
    #[must_use]
    pub fn total_input_tokens(&self) -> u64 {
        self.input_tokens
            .saturating_add(self.cache_read_tokens)
            .saturating_add(self.cache_write_tokens)
    }

    /// All input and output.
    #[must_use]
    pub fn total_tokens(&self) -> u64 {
        self.total_input_tokens().saturating_add(self.output_tokens)
    }
}

impl Add for Usage {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        Self {
            input_tokens: self.input_tokens.saturating_add(other.input_tokens),
            output_tokens: self.output_tokens.saturating_add(other.output_tokens),
            cache_read_tokens: self.cache_read_tokens.saturating_add(other.cache_read_tokens),
            cache_write_tokens: self.cache_write_tokens.saturating_add(other.cache_write_tokens),
        }
    }
}

impl AddAssign for Usage {
    fn add_assign(&mut self, other: Self) {
        *self = *self + other;
    }
}

/// Why the provider stopped a model call.
///
/// Limits the agent sets (turns, budget) are not stop reasons: they are part of the agent's outcome.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum StopReason {
    /// The model finished its answer.
    EndTurn,
    /// The model wants tools run before it goes on.
    ToolUse,
    /// The output token limit cut the answer.
    MaxTokens,
    /// A stop sequence of the request was produced.
    StopSequence,
    /// The model declined to answer.
    Refusal,
}
