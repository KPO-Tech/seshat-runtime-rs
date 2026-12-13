//! A spreadsheet formula engine and the `calculate` tool.
//!
//! The same engine computes the formulas of the workbooks `write_xlsx` makes, so that a file carries the values the formulas
//! give, and answers the model's own questions (a loan payment, an internal rate of return, a median) exactly instead of by
//! hand. It reads what a spreadsheet writes after the `=`: arithmetic, comparisons, text, cell references and ranges, and
//! about fifty functions (sums, statistics, rounding, conditions, and the financial functions `PMT`, `FV`, `PV`, `NPER`,
//! `RATE`, `NPV`, `IRR`, `RRI`). A function it does not know gives `#NAME?`, and nothing it computes is guessed.
//!
//! ```
//! use seshat_tools_calc::{evaluate, parse, Context, Value};
//!
//! struct NoCells;
//! impl Context for NoCells {
//!     fn cell(&self, _sheet: &str, _row: u32, _column: u16) -> Value {
//!         Value::Empty
//!     }
//! }
//!
//! let payment = parse("=ROUND(PMT(8%/12, 120, -5000000), 2)").unwrap();
//! assert_eq!(evaluate(&payment, &NoCells, "").shown(), "60663.8");
//! ```

mod eval;
mod finance;
mod parse;
mod tool;
mod value;

pub use eval::Context;
pub use tool::{Calculate, CalculateArgs};
pub use value::{ErrorCode, Value, format_number};

use seshat_agent_tools::ToolRegistry;

/// A parsed formula, ready to be evaluated any number of times.
#[derive(Clone, Debug, PartialEq)]
pub struct Formula(parse::Expr);

/// The formula `text` (with or without its leading `=`).
///
/// # Errors
///
/// What is wrong with it, for the person who wrote it.
pub fn parse(text: &str) -> Result<Formula, String> {
    parse::parse(text).map(Formula)
}

/// The value of `formula` as a formula of the sheet `sheet` computes it, reading cells and names through `context`.
#[must_use]
pub fn evaluate(formula: &Formula, context: &dyn Context, sheet: &str) -> Value {
    eval::evaluate(&formula.0, context, sheet)
}

/// Registers the `calculate` tool.
///
/// # Errors
///
/// As [`ToolRegistry::register`]: a tool of the same name is already there.
pub fn register(registry: &mut ToolRegistry) -> seshat_core_types::Result<()> {
    registry.register_typed(Calculate)
}
