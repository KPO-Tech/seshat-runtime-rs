//! What tokens cost: a [`Price`] per model, the [`Cost`] of a [`Usage`], and a [`PriceTable`] a host fills.
//!
//! ```
//! use seshat_core_types::{Price, PriceTable, Usage};
//!
//! let table = PriceTable::from_json(r#"{"claude-x": {"input": 3, "output": 15, "cache_read": 0.3}}"#).unwrap();
//! let price = table.get("claude-x-20261101").unwrap();
//! let usage = Usage { input_tokens: 1_000, output_tokens: 200, cache_read_tokens: 10_000, cache_write_tokens: 0 };
//! assert_eq!(price.cost(&usage).micro_usd(), 3_000 + 3_000 + 3_000);
//! assert_eq!(price.cost(&usage).to_string(), "$0.009000");
//! ```

use std::collections::BTreeMap;
use std::fmt;
use std::ops::{Add, AddAssign};

use serde::{Deserialize, Serialize};

use crate::{Error, ErrorKind, Usage};

/// The price of a model, in US dollars per million tokens.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Price {
    /// Uncached input.
    pub input: f64,
    /// Output, reasoning included.
    pub output: f64,
    /// Input read from the prompt cache; the input price when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_read: Option<f64>,
    /// Input written to the prompt cache; the input price when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write: Option<f64>,
}

impl Price {
    /// `input` and `output` dollars per million tokens, cache tokens at the input price.
    #[must_use]
    pub fn new(input: f64, output: f64) -> Self {
        Self {
            input,
            output,
            cache_read: None,
            cache_write: None,
        }
    }

    /// Sets the price of cache reads and of cache writes.
    #[must_use]
    pub fn with_cache(mut self, read: f64, write: f64) -> Self {
        self.cache_read = Some(read);
        self.cache_write = Some(write);
        self
    }

    /// What `usage` costs at this price.
    #[must_use]
    pub fn cost(&self, usage: &Usage) -> Cost {
        // A token at `price` dollars per million costs `price` micro-dollars: sum, then round once.
        #[allow(clippy::cast_precision_loss)] // Token counts stay far below 2^53.
        let micro = usage.input_tokens as f64 * self.input
            + usage.output_tokens as f64 * self.output
            + usage.cache_read_tokens as f64 * self.cache_read.unwrap_or(self.input)
            + usage.cache_write_tokens as f64 * self.cache_write.unwrap_or(self.input);
        // Negative or not-a-number prices give zero; a float-to-integer cast saturates, so a huge amount stays `u64::MAX`.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let micro = if micro.is_finite() && micro > 0.0 {
            micro.round() as u64
        } else {
            0
        };
        Cost(micro)
    }
}

/// An amount in whole micro-dollars (millionths of a US dollar), so sums are exact.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Cost(u64);

impl Cost {
    /// `micro_usd` micro-dollars.
    #[must_use]
    pub fn from_micro_usd(micro_usd: u64) -> Self {
        Self(micro_usd)
    }

    /// The amount in micro-dollars.
    #[must_use]
    pub fn micro_usd(self) -> u64 {
        self.0
    }

    /// The amount in dollars, for display.
    #[must_use]
    #[allow(clippy::cast_precision_loss)] // Display only: amounts below 2^53 micro-dollars are exact.
    pub fn usd(self) -> f64 {
        self.0 as f64 / 1_000_000.0
    }
}

impl fmt::Display for Cost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "${}.{:06}", self.0 / 1_000_000, self.0 % 1_000_000)
    }
}

impl Add for Cost {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        Self(self.0.saturating_add(other.0))
    }
}

impl AddAssign for Cost {
    fn add_assign(&mut self, other: Self) {
        *self = *self + other;
    }
}

/// Prices by model id, filled by the host.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PriceTable {
    prices: BTreeMap<String, Price>,
}

impl PriceTable {
    /// An empty table.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the price of `model`.
    #[must_use]
    pub fn with(mut self, model: impl Into<String>, price: Price) -> Self {
        self.prices.insert(model.into(), price);
        self
    }

    /// A table read from JSON: an object of model ids, each `{"input", "output", "cache_read"?, "cache_write"?}`.
    ///
    /// # Errors
    ///
    /// An [`ErrorKind::InvalidInput`] error saying what is wrong with the JSON.
    pub fn from_json(json: &str) -> crate::Result<Self> {
        let prices = serde_json::from_str(json)
            .map_err(|error| Error::new(ErrorKind::InvalidInput, format!("the price table: {error}")))?;
        Ok(Self { prices })
    }

    /// The price of `model`: its own, else that of the longest id it starts with (`claude-x` for
    /// `claude-x-20261101`).
    #[must_use]
    pub fn get(&self, model: &str) -> Option<Price> {
        if let Some(price) = self.prices.get(model) {
            return Some(*price);
        }
        self.prices
            .iter()
            .filter(|(id, _)| model.starts_with(id.as_str()))
            .max_by_key(|(id, _)| id.len())
            .map(|(_, price)| *price)
    }

    /// How many models it prices.
    #[must_use]
    pub fn len(&self) -> usize {
        self.prices.len()
    }

    /// Whether it prices none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.prices.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::{Cost, Price, PriceTable};
    use crate::Usage;

    #[test]
    fn costs_round_once_and_cache_falls_back_to_input() {
        let usage = Usage {
            input_tokens: 1,
            output_tokens: 1,
            cache_read_tokens: 1,
            cache_write_tokens: 1,
        };
        // 0.4 + 0.4 + 0.4 + 0.4 micro-dollars: 1.6, rounded once to 2 (rounding each would give 0).
        assert_eq!(Price::new(0.4, 0.4).cost(&usage).micro_usd(), 2);
        assert_eq!(Price::new(1.0, 2.0).with_cache(0.0, 10.0).cost(&usage).micro_usd(), 13);
        assert_eq!(Price::new(-5.0, f64::NAN).cost(&usage), Cost::default());
        assert_eq!(Cost::from_micro_usd(1_234_567).to_string(), "$1.234567");
        assert_eq!(
            (Cost::from_micro_usd(u64::MAX) + Cost::from_micro_usd(1)).micro_usd(),
            u64::MAX
        );
    }

    #[test]
    fn the_longest_prefix_prices_a_dated_id() {
        let table = PriceTable::new()
            .with("gpt", Price::new(1.0, 1.0))
            .with("gpt-9", Price::new(2.0, 2.0))
            .with("gpt-9-mini", Price::new(3.0, 3.0));
        assert_eq!(table.get("gpt-9-mini-2026").map(|p| p.input), Some(3.0));
        assert_eq!(table.get("gpt-9-2026").map(|p| p.input), Some(2.0));
        assert_eq!(table.get("gpt-9").map(|p| p.input), Some(2.0));
        assert_eq!(table.get("claude"), None);
        assert!(PriceTable::from_json(r#"{"m": {"input": "cheap"}}"#).is_err());
    }
}
