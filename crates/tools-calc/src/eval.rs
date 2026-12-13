//! Evaluating a parsed formula against a grid of cells, with the functions a financial study needs.
// Counts of cells become numbers of a spreadsheet (f64) and rounded positions become indexes: the values are far below
// 2^52 (a range holds at most a million cells), so no cast here loses anything.
#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]

use std::cmp::Ordering;

use super::finance;
use super::parse::{Expr, Op, Reference};
use super::value::{ErrorCode, Value};

/// The most cells a range may hold.
const MAX_RANGE_CELLS: u64 = 1_000_000;

/// Where the values of cells and names come from.
pub trait Context {
    /// The value of a cell (0-based row and column) of a sheet; `Value::Error(ErrorCode::Ref)` when there is no such
    /// sheet.
    fn cell(&self, sheet: &str, row: u32, column: u16) -> Value;

    /// The value of a name, if it has one.
    fn name(&self, _name: &str) -> Option<Value> {
        None
    }
}

/// An argument once evaluated: a value, or the values of a range (row by row).
enum Item {
    Scalar(Value),
    Range(Vec<Value>),
}

/// The value of `expr`, as a formula of the sheet `sheet` computes it.
#[must_use]
pub(crate) fn evaluate(expr: &Expr, context: &dyn Context, sheet: &str) -> Value {
    Evaluator { context }.value(expr, sheet)
}

struct Evaluator<'a> {
    context: &'a dyn Context,
}

fn error(code: ErrorCode) -> Value {
    Value::Error(code)
}

impl Evaluator<'_> {
    fn value(&self, expr: &Expr, sheet: &str) -> Value {
        match self.item(expr, sheet) {
            Item::Scalar(value) => value,
            Item::Range(_) => error(ErrorCode::Value),
        }
    }

    fn number(&self, expr: &Expr, sheet: &str) -> Result<f64, ErrorCode> {
        self.value(expr, sheet).number()
    }

    fn item(&self, expr: &Expr, sheet: &str) -> Item {
        match expr {
            Expr::Number(number) => Item::Scalar(Value::Number(*number)),
            Expr::Text(text) => Item::Scalar(Value::Text(text.clone())),
            Expr::Bool(value) => Item::Scalar(Value::Bool(*value)),
            Expr::Name(name) if name.is_empty() => Item::Scalar(Value::Empty),
            Expr::Name(name) => Item::Scalar(self.context.name(name).unwrap_or_else(|| error(ErrorCode::Name))),
            Expr::Cell(reference) => Item::Scalar(self.cell(reference, sheet)),
            Expr::Range(first, last) => self.range(first, last, sheet),
            Expr::Negate(inner) => Item::Scalar(match self.number(inner, sheet) {
                Ok(number) => Value::Number(-number),
                Err(code) => error(code),
            }),
            Expr::Percent(inner) => Item::Scalar(match self.number(inner, sheet) {
                Ok(number) => Value::Number(number / 100.0),
                Err(code) => error(code),
            }),
            Expr::Binary(op, left, right) => Item::Scalar(self.binary(*op, left, right, sheet)),
            Expr::Call(name, arguments) => Item::Scalar(self.call(name, arguments, sheet)),
        }
    }

    fn cell(&self, reference: &Reference, sheet: &str) -> Value {
        self.context.cell(
            reference.sheet.as_deref().unwrap_or(sheet),
            reference.row,
            reference.column,
        )
    }

    fn range(&self, first: &Reference, last: &Reference, sheet: &str) -> Item {
        let (row_a, row_b) = (first.row.min(last.row), first.row.max(last.row));
        let (column_a, column_b) = (first.column.min(last.column), first.column.max(last.column));
        let count = u64::from(row_b - row_a + 1) * u64::from(column_b - column_a + 1);
        if count > MAX_RANGE_CELLS {
            return Item::Scalar(error(ErrorCode::Value));
        }
        let sheet = first.sheet.as_deref().unwrap_or(sheet);
        let mut values = Vec::new();
        for row in row_a..=row_b {
            for column in column_a..=column_b {
                values.push(self.context.cell(sheet, row, column));
            }
        }
        Item::Range(values)
    }

    fn binary(&self, op: Op, left: &Expr, right: &Expr, sheet: &str) -> Value {
        let left = self.value(left, sheet);
        let right = self.value(right, sheet);
        if let Value::Error(code) = left {
            return error(code);
        }
        if let Value::Error(code) = right {
            return error(code);
        }
        match op {
            Op::Concat => match (left.text(), right.text()) {
                (Ok(a), Ok(b)) => Value::Text(a + &b),
                (Err(code), _) | (_, Err(code)) => error(code),
            },
            Op::Eq | Op::Ne | Op::Lt | Op::Le | Op::Gt | Op::Ge => {
                let order = compare(&left, &right);
                Value::Bool(match op {
                    Op::Eq => order == Ordering::Equal,
                    Op::Ne => order != Ordering::Equal,
                    Op::Lt => order == Ordering::Less,
                    Op::Le => order != Ordering::Greater,
                    Op::Gt => order == Ordering::Greater,
                    _ => order != Ordering::Less,
                })
            }
            Op::Add | Op::Sub | Op::Mul | Op::Div | Op::Pow => {
                let (a, b) = match (left.number(), right.number()) {
                    (Ok(a), Ok(b)) => (a, b),
                    (Err(code), _) | (_, Err(code)) => return error(code),
                };
                let result = match op {
                    Op::Add => a + b,
                    Op::Sub => a - b,
                    Op::Mul => a * b,
                    Op::Div => {
                        if b == 0.0 {
                            return error(ErrorCode::Div0);
                        }
                        a / b
                    }
                    _ => {
                        if a == 0.0 && b < 0.0 {
                            return error(ErrorCode::Div0);
                        }
                        a.powf(b)
                    }
                };
                number_or_error(result)
            }
        }
    }

    fn items(&self, arguments: &[Expr], sheet: &str) -> Vec<Item> {
        arguments.iter().map(|argument| self.item(argument, sheet)).collect()
    }

    #[allow(clippy::too_many_lines)] // One arm per function: a table, not a flow.
    fn call(&self, name: &str, arguments: &[Expr], sheet: &str) -> Value {
        // The functions that must not evaluate every argument.
        match name {
            "IF" => return self.conditional(arguments, sheet),
            "IFERROR" => {
                let [value, fallback] = arguments else {
                    return error(ErrorCode::Value);
                };
                return match self.value(value, sheet) {
                    Value::Error(_) => self.value(fallback, sheet),
                    other => other,
                };
            }
            _ => {}
        }
        let items = self.items(arguments, sheet);
        let result = match name {
            "SUM" => numbers(&items).map(|values| Value::Number(values.iter().sum())),
            "PRODUCT" => numbers(&items).map(|values| Value::Number(values.iter().product())),
            "AVERAGE" => numbers(&items).and_then(|values| {
                if values.is_empty() {
                    Err(ErrorCode::Div0)
                } else {
                    Ok(Value::Number(values.iter().sum::<f64>() / values.len() as f64))
                }
            }),
            "MIN" => {
                numbers(&items).map(|values| Value::Number(values.iter().copied().reduce(f64::min).unwrap_or(0.0)))
            }
            "MAX" => {
                numbers(&items).map(|values| Value::Number(values.iter().copied().reduce(f64::max).unwrap_or(0.0)))
            }
            "COUNT" => Ok(Value::Number(count_numbers(&items) as f64)),
            "COUNTA" => Ok(Value::Number(count_filled(&items) as f64)),
            "MEDIAN" => numbers(&items).and_then(|mut values| {
                if values.is_empty() {
                    return Err(ErrorCode::Num);
                }
                values.sort_by(f64::total_cmp);
                let middle = values.len() / 2;
                Ok(Value::Number(if values.len() % 2 == 1 {
                    values[middle]
                } else {
                    f64::midpoint(values[middle - 1], values[middle])
                }))
            }),
            "STDEV" | "STDEV.S" => numbers(&items).and_then(|values| deviation(&values, true)),
            "STDEV.P" | "STDEVP" => numbers(&items).and_then(|values| deviation(&values, false)),
            "VAR" | "VAR.S" => numbers(&items).and_then(|values| variance(&values, true).map(Value::Number)),
            "VAR.P" | "VARP" => numbers(&items).and_then(|values| variance(&values, false).map(Value::Number)),
            "PERCENTILE" => percentile(&items),
            "SUMPRODUCT" => sumproduct(&items),
            "SUMIF" => conditional_sum(&items, true),
            "COUNTIF" => conditional_sum(&items, false),
            "ABS" => one(&items).map(|x| Value::Number(x.abs())),
            "SQRT" => one(&items).and_then(|x| {
                if x < 0.0 {
                    Err(ErrorCode::Num)
                } else {
                    Ok(Value::Number(x.sqrt()))
                }
            }),
            "EXP" => one(&items).map(|x| number_or_error(x.exp())),
            "LN" => one(&items).and_then(|x| {
                if x <= 0.0 {
                    Err(ErrorCode::Num)
                } else {
                    Ok(Value::Number(x.ln()))
                }
            }),
            "LOG10" => one(&items).and_then(|x| {
                if x <= 0.0 {
                    Err(ErrorCode::Num)
                } else {
                    Ok(Value::Number(x.log10()))
                }
            }),
            "LOG" => (|| {
                let x = scalar_number(&items, 0)?;
                let base = optional_number(&items, 1, 10.0)?;
                if x <= 0.0 || base <= 0.0 || (base - 1.0).abs() < f64::EPSILON {
                    return Err(ErrorCode::Num);
                }
                Ok(Value::Number(x.ln() / base.ln()))
            })(),
            "INT" => one(&items).map(|x| Value::Number(x.floor())),
            "PI" => Ok(Value::Number(std::f64::consts::PI)),
            "POWER" => (|| {
                let a = scalar_number(&items, 0)?;
                let b = scalar_number(&items, 1)?;
                if a == 0.0 && b < 0.0 {
                    return Err(ErrorCode::Div0);
                }
                Ok(number_or_error(a.powf(b)))
            })(),
            "MOD" => (|| {
                let a = scalar_number(&items, 0)?;
                let b = scalar_number(&items, 1)?;
                if b == 0.0 {
                    return Err(ErrorCode::Div0);
                }
                Ok(Value::Number(a - b * (a / b).floor()))
            })(),
            "ROUND" | "ROUNDUP" | "ROUNDDOWN" => (|| {
                let x = scalar_number(&items, 0)?;
                let digits = optional_number(&items, 1, 0.0)?;
                Ok(Value::Number(round(x, digits, name)))
            })(),
            "AND" | "OR" => truths(&items).map(|values| {
                Value::Bool(if name == "AND" {
                    values.iter().all(|v| *v)
                } else {
                    values.iter().any(|v| *v)
                })
            }),
            "NOT" => items
                .first()
                .map_or(Err(ErrorCode::Value), |item| scalar(item).and_then(|v| v.truth()))
                .map(|truth| Value::Bool(!truth)),
            "CONCAT" | "CONCATENATE" => texts(&items).map(|parts| Value::Text(parts.concat())),
            "LEN" => items
                .first()
                .map_or(Err(ErrorCode::Value), |item| scalar(item).and_then(|v| v.text()))
                .map(|text| Value::Number(text.chars().count() as f64)),
            "PMT" => finance_call(&items, 3, |a| finance::pmt(a[0], a[1], a[2], a[3], a[4]), &[0.0, 0.0]),
            "FV" => finance_call(&items, 3, |a| finance::fv(a[0], a[1], a[2], a[3], a[4]), &[0.0, 0.0]),
            "PV" => finance_call(&items, 3, |a| finance::pv(a[0], a[1], a[2], a[3], a[4]), &[0.0, 0.0]),
            "NPER" => finance_call(&items, 3, |a| finance::nper(a[0], a[1], a[2], a[3], a[4]), &[0.0, 0.0]),
            "RATE" => finance_call(
                &items,
                3,
                |a| finance::rate(a[0], a[1], a[2], a[3], a[4], a[5]),
                &[0.0, 0.0, 0.1],
            ),
            "RRI" => finance_call(&items, 3, |a| finance::rri(a[0], a[1], a[2]), &[]),
            "NPV" => (|| {
                let rate = scalar_number(&items, 0)?;
                let flows = numbers(&items[1.min(items.len())..])?;
                finance::npv(rate, &flows).map(Value::Number)
            })(),
            "IRR" => (|| {
                // `IRR(range, [guess])`; written with plain numbers (`IRR(-1000, 300, 400)`), they are all cash flows.
                let (flows, guess) = if matches!(items.first(), Some(Item::Range(_))) {
                    (numbers(&items[..1])?, optional_number(&items, 1, 0.1)?)
                } else {
                    (numbers(&items)?, 0.1)
                };
                finance::irr(&flows, guess).map(Value::Number)
            })(),
            _ => Err(ErrorCode::Name),
        };
        result.unwrap_or_else(Value::Error)
    }

    fn conditional(&self, arguments: &[Expr], sheet: &str) -> Value {
        if arguments.len() < 2 || arguments.len() > 3 {
            return error(ErrorCode::Value);
        }
        match self.value(&arguments[0], sheet).truth() {
            Ok(true) => self.value(&arguments[1], sheet),
            Ok(false) => arguments
                .get(2)
                .map_or(Value::Bool(false), |other| self.value(other, sheet)),
            Err(code) => error(code),
        }
    }
}

fn number_or_error(number: f64) -> Value {
    if number.is_finite() {
        Value::Number(number)
    } else {
        error(ErrorCode::Num)
    }
}

/// The order of two values: numbers before texts before booleans; an empty cell is 0 or "" by what it meets.
fn compare(left: &Value, right: &Value) -> Ordering {
    let rank = |value: &Value| match value {
        Value::Number(_) | Value::Empty => 0,
        Value::Text(_) => 1,
        _ => 2,
    };
    match (left, right) {
        (Value::Empty, Value::Text(text)) => String::new().cmp(&text.to_lowercase()),
        (Value::Text(text), Value::Empty) => text.to_lowercase().cmp(&String::new()),
        (Value::Text(a), Value::Text(b)) => a.to_lowercase().cmp(&b.to_lowercase()),
        (Value::Bool(a), Value::Bool(b)) => a.cmp(b),
        (a, b) if rank(a) == rank(b) => {
            let a = a.number().unwrap_or(0.0);
            let b = b.number().unwrap_or(0.0);
            a.partial_cmp(&b).unwrap_or(Ordering::Equal)
        }
        (a, b) => rank(a).cmp(&rank(b)),
    }
}

fn scalar(item: &Item) -> Result<Value, ErrorCode> {
    match item {
        Item::Scalar(Value::Error(code)) => Err(*code),
        Item::Scalar(value) => Ok(value.clone()),
        Item::Range(_) => Err(ErrorCode::Value),
    }
}

fn scalar_number(items: &[Item], index: usize) -> Result<f64, ErrorCode> {
    items.get(index).ok_or(ErrorCode::Value).and_then(scalar)?.number()
}

/// The argument at `index` as a number, or `default` when it is missing or empty.
fn optional_number(items: &[Item], index: usize, default: f64) -> Result<f64, ErrorCode> {
    match items.get(index) {
        None | Some(Item::Scalar(Value::Empty)) => Ok(default),
        Some(item) => scalar(item)?.number(),
    }
}

fn one(items: &[Item]) -> Result<f64, ErrorCode> {
    if items.len() != 1 {
        return Err(ErrorCode::Value);
    }
    scalar_number(items, 0)
}

/// The numbers of the arguments: the numbers of the ranges, and the arguments written in the formula (a text that is
/// not a number is `#VALUE!`). An error in a value is the error of the function.
fn numbers(items: &[Item]) -> Result<Vec<f64>, ErrorCode> {
    let mut out = Vec::new();
    for item in items {
        match item {
            Item::Scalar(Value::Empty) => {}
            Item::Scalar(value) => out.push(value.number()?),
            Item::Range(values) => {
                for value in values {
                    match value {
                        Value::Number(number) => out.push(*number),
                        Value::Error(code) => return Err(*code),
                        _ => {}
                    }
                }
            }
        }
    }
    Ok(out)
}

fn count_numbers(items: &[Item]) -> usize {
    items
        .iter()
        .map(|item| match item {
            Item::Scalar(value) => usize::from(matches!(value, Value::Number(_) | Value::Bool(_))),
            Item::Range(values) => values.iter().filter(|v| matches!(v, Value::Number(_))).count(),
        })
        .sum()
}

fn count_filled(items: &[Item]) -> usize {
    items
        .iter()
        .map(|item| match item {
            Item::Scalar(value) => usize::from(*value != Value::Empty),
            Item::Range(values) => values.iter().filter(|v| **v != Value::Empty).count(),
        })
        .sum()
}

fn truths(items: &[Item]) -> Result<Vec<bool>, ErrorCode> {
    let mut out = Vec::new();
    for item in items {
        match item {
            Item::Scalar(value) => out.push(value.truth()?),
            Item::Range(values) => {
                for value in values {
                    match value {
                        Value::Bool(truth) => out.push(*truth),
                        Value::Number(number) => out.push(*number != 0.0),
                        Value::Error(code) => return Err(*code),
                        _ => {}
                    }
                }
            }
        }
    }
    if out.is_empty() { Err(ErrorCode::Value) } else { Ok(out) }
}

fn texts(items: &[Item]) -> Result<Vec<String>, ErrorCode> {
    let mut out = Vec::new();
    for item in items {
        match item {
            Item::Scalar(value) => out.push(value.text()?),
            Item::Range(values) => {
                for value in values {
                    out.push(value.text()?);
                }
            }
        }
    }
    Ok(out)
}

fn variance(values: &[f64], sample: bool) -> Result<f64, ErrorCode> {
    let count = values.len() as f64;
    if values.is_empty() || (sample && values.len() < 2) {
        return Err(ErrorCode::Div0);
    }
    let mean = values.iter().sum::<f64>() / count;
    let squares: f64 = values.iter().map(|v| (v - mean).powi(2)).sum();
    Ok(squares / if sample { count - 1.0 } else { count })
}

fn deviation(values: &[f64], sample: bool) -> Result<Value, ErrorCode> {
    variance(values, sample).map(|v| Value::Number(v.sqrt()))
}

fn percentile(items: &[Item]) -> Result<Value, ErrorCode> {
    let [data, k] = items else {
        return Err(ErrorCode::Value);
    };
    let mut values = numbers(std::slice::from_ref(data))?;
    let k = scalar(k)?.number()?;
    if values.is_empty() || !(0.0..=1.0).contains(&k) {
        return Err(ErrorCode::Num);
    }
    values.sort_by(f64::total_cmp);
    let position = k * (values.len() - 1) as f64;
    let below = position.floor();
    let weight = position - below;
    let index = below as usize;
    let next = values.get(index + 1).copied().unwrap_or(values[index]);
    Ok(Value::Number(values[index] + weight * (next - values[index])))
}

fn sumproduct(items: &[Item]) -> Result<Value, ErrorCode> {
    let mut columns: Vec<Vec<f64>> = Vec::new();
    for item in items {
        match item {
            Item::Range(values) => columns.push(
                values
                    .iter()
                    .map(|value| match value {
                        Value::Number(number) => Ok(*number),
                        Value::Error(code) => Err(*code),
                        _ => Ok(0.0),
                    })
                    .collect::<Result<_, _>>()?,
            ),
            Item::Scalar(value) => columns.push(vec![value.number()?]),
        }
    }
    let Some(first) = columns.first() else {
        return Err(ErrorCode::Value);
    };
    if columns.iter().any(|column| column.len() != first.len()) {
        return Err(ErrorCode::Value);
    }
    let total = (0..first.len())
        .map(|index| columns.iter().map(|column| column[index]).product::<f64>())
        .sum();
    Ok(Value::Number(total))
}

/// `SUMIF(range, criterion, [sum_range])` when `sum` is set, `COUNTIF(range, criterion)` otherwise.
fn conditional_sum(items: &[Item], sum: bool) -> Result<Value, ErrorCode> {
    let (Some(Item::Range(range)), Some(criterion)) = (items.first(), items.get(1)) else {
        return Err(ErrorCode::Value);
    };
    let criterion = Criterion::new(&scalar(criterion)?);
    let sums = match items.get(2) {
        Some(Item::Range(values)) if sum => values,
        _ => range,
    };
    let mut total = 0.0;
    for (index, value) in range.iter().enumerate() {
        if !criterion.matches(value) {
            continue;
        }
        if sum {
            if let Some(Value::Number(number)) = sums.get(index) {
                total += number;
            }
        } else {
            total += 1.0;
        }
    }
    Ok(Value::Number(total))
}

/// What `SUMIF` and `COUNTIF` select by: `>5`, `<=2`, `<>x`, `=x`, or a value to equal.
struct Criterion {
    op: Op,
    operand: Value,
}

impl Criterion {
    fn new(value: &Value) -> Self {
        let Value::Text(text) = value else {
            return Self {
                op: Op::Eq,
                operand: value.clone(),
            };
        };
        let (op, rest) = ["<>", "<=", ">=", "<", ">", "="]
            .iter()
            .find_map(|prefix| {
                text.strip_prefix(prefix).map(|rest| {
                    let op = match *prefix {
                        "<>" => Op::Ne,
                        "<=" => Op::Le,
                        ">=" => Op::Ge,
                        "<" => Op::Lt,
                        ">" => Op::Gt,
                        _ => Op::Eq,
                    };
                    (op, rest)
                })
            })
            .unwrap_or((Op::Eq, text.as_str()));
        let operand = match Value::Text(rest.to_owned()).number() {
            Ok(number) if !rest.trim().is_empty() => Value::Number(number),
            _ => Value::Text(rest.to_owned()),
        };
        Self { op, operand }
    }

    fn matches(&self, cell: &Value) -> bool {
        let comparable = matches!(
            (cell, &self.operand),
            (Value::Number(_), Value::Number(_)) | (Value::Text(_), Value::Text(_))
        );
        if !comparable {
            return self.op == Op::Ne;
        }
        let order = compare(cell, &self.operand);
        match self.op {
            Op::Eq => order == Ordering::Equal,
            Op::Ne => order != Ordering::Equal,
            Op::Lt => order == Ordering::Less,
            Op::Le => order != Ordering::Greater,
            Op::Gt => order == Ordering::Greater,
            _ => order != Ordering::Less,
        }
    }
}

fn round(x: f64, digits: f64, name: &str) -> f64 {
    let digits = digits.trunc().clamp(-15.0, 15.0);
    let factor = 10f64.powf(digits);
    let scaled = x * factor;
    // A hair of tolerance so that 2.675 rounds to 2.68 as a spreadsheet does, not to 2.67 by binary noise.
    let nudged = scaled * (1.0 + 1e-12);
    let rounded = match name {
        "ROUNDUP" => (scaled.abs() - 1e-9 * scaled.abs()).ceil().copysign(scaled),
        "ROUNDDOWN" => (scaled.abs() + 1e-9 * scaled.abs()).floor().copysign(scaled),
        _ => nudged.round(),
    };
    rounded / factor
}

/// A financial function: `required` arguments, then optional ones with `defaults` (the first optional one is the
/// first default). The closure gets all arguments, filled in.
fn finance_call(
    items: &[Item],
    required: usize,
    function: impl Fn(&[f64]) -> Result<f64, ErrorCode>,
    defaults: &[f64],
) -> Result<Value, ErrorCode> {
    if items.len() < required || items.len() > required + defaults.len() {
        return Err(ErrorCode::Value);
    }
    let mut arguments = Vec::new();
    for index in 0..required {
        arguments.push(scalar_number(items, index)?);
    }
    for (offset, default) in defaults.iter().enumerate() {
        arguments.push(optional_number(items, required + offset, *default)?);
    }
    // The closures index up to the fifth (sixth for RATE) argument: fill what the function does not take.
    while arguments.len() < 6 {
        arguments.push(0.0);
    }
    function(&arguments).map(Value::Number)
}

#[cfg(test)]
mod tests {
    use super::{Context, evaluate};
    use crate::parse::parse;
    use crate::value::{ErrorCode, Value};

    /// Sheet `S`: A1:A4 = 10, 20, 30, "x"; B1 = 2.
    struct Grid;

    impl Context for Grid {
        fn cell(&self, sheet: &str, row: u32, column: u16) -> Value {
            if sheet != "S" {
                return Value::Error(ErrorCode::Ref);
            }
            match (row, column) {
                (0, 0) => Value::Number(10.0),
                (1, 0) => Value::Number(20.0),
                (2, 0) => Value::Number(30.0),
                (3, 0) => Value::Text("x".into()),
                (0, 1) => Value::Number(2.0),
                _ => Value::Empty,
            }
        }

        fn name(&self, name: &str) -> Option<Value> {
            (name == "rate").then_some(Value::Number(0.08))
        }
    }

    fn calc(formula: &str) -> String {
        evaluate(&parse(formula).unwrap(), &Grid, "S").shown()
    }

    #[test]
    fn arithmetic_follows_the_spreadsheet() {
        assert_eq!(calc("=1+2*3"), "7");
        assert_eq!(calc("=-2^2"), "4");
        assert_eq!(calc("=2^3^2"), "64");
        assert_eq!(calc("=10%*5"), "0.5");
        assert_eq!(calc("=0.1+0.2"), "0.3");
        assert_eq!(calc("=1/0"), "#DIV/0!");
        assert_eq!(calc("=\"a\"+1"), "#VALUE!");
        assert_eq!(calc("=\"3\"+1"), "4");
        assert_eq!(calc("=\"ab\"&1&TRUE"), "ab1TRUE");
        assert_eq!(calc("=(-8)^(1/3)"), "#NUM!");
    }

    #[test]
    fn cells_ranges_and_names_are_read() {
        assert_eq!(calc("=A1+B1"), "12");
        assert_eq!(calc("=S!A2*rate"), "1.6");
        assert_eq!(calc("=SUM(A1:A4)"), "60");
        assert_eq!(calc("=AVERAGE(A1:A3)"), "20");
        assert_eq!(calc("=COUNT(A1:A4)"), "3");
        assert_eq!(calc("=COUNTA(A1:A4;B1;C9)"), "5");
        assert_eq!(calc("=Other!A1"), "#REF!");
        assert_eq!(calc("=unknown"), "#NAME?");
        assert_eq!(calc("=NOSUCH(1)"), "#NAME?");
        assert_eq!(calc("=A1:A2"), "#VALUE!");
    }

    #[test]
    fn logic_and_conditions_are_lazy() {
        assert_eq!(calc("=IF(A1>5, \"big\", \"small\")"), "big");
        assert_eq!(calc("=IF(A1>50, 1/0, 7)"), "7");
        assert_eq!(calc("=IFERROR(1/0, -1)"), "-1");
        assert_eq!(calc("=AND(A1>5, B1=2)"), "TRUE");
        assert_eq!(calc("=OR(A1<5, B1<>2)"), "FALSE");
        assert_eq!(calc("=SUMIF(A1:A4, \">15\")"), "50");
        assert_eq!(calc("=COUNTIF(A1:A4, \"x\")"), "1");
        assert_eq!(calc("=SUMPRODUCT(A1:A3, A1:A3)"), "1400");
    }

    #[test]
    fn statistics_and_rounding_give_the_usual_figures() {
        assert_eq!(calc("=MEDIAN(A1:A3, 5)"), "15");
        assert_eq!(calc("=STDEV(A1:A3)"), "10");
        assert_eq!(calc("=VAR.P(A1:A3)"), "66.6666666666667");
        assert_eq!(calc("=PERCENTILE(A1:A3, 0.25)"), "15");
        assert_eq!(calc("=ROUND(2.675, 2)"), "2.68");
        assert_eq!(calc("=ROUND(-2.5, 0)"), "-3");
        assert_eq!(calc("=ROUND(1234.5, -2)"), "1200");
        assert_eq!(calc("=ROUNDUP(2.121, 2)"), "2.13");
        assert_eq!(calc("=ROUNDDOWN(-2.129, 2)"), "-2.12");
        assert_eq!(calc("=MOD(-3, 2)"), "1");
        assert_eq!(calc("=INT(-1.5)"), "-2");
        assert_eq!(calc("=LOG(8, 2)"), "3");
    }

    #[test]
    fn finance_functions_are_reached_with_their_defaults() {
        assert_eq!(calc("=ROUND(PMT(0.08/12, 120, -5000000), 2)"), "60663.8");
        assert_eq!(calc("=ROUND(FV(0.05, 10, 0, -1000), 2)"), "1628.89");
        assert_eq!(calc("=ROUND(NPV(0.1, 100, 100, 100), 2)"), "248.69");
        assert_eq!(calc("=ROUND(IRR(A1:A3), 4)"), "#NUM!");
        assert_eq!(calc("=ROUND(RRI(5, 1000, 1469.328077), 4)"), "0.08");
        assert_eq!(calc("=PMT(0.01, 12)"), "#VALUE!");
    }
}
