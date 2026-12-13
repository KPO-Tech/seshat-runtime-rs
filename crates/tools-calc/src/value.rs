//! The values of the formula engine and how they are shown.

use std::fmt;

/// The errors a formula can give, as the spreadsheet names them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorCode {
    /// `#DIV/0!`: a division by zero.
    Div0,
    /// `#VALUE!`: a value of the wrong kind (text where a number is needed).
    Value,
    /// `#REF!`: a cell or a sheet that does not exist.
    Ref,
    /// `#NAME?`: a name or a function the engine does not know.
    Name,
    /// `#NUM!`: a number that cannot be (a root of a negative, no solution found).
    Num,
    /// `#N/A`: no value available.
    Na,
    /// `#CIRC!`: a cell that depends on itself.
    Circular,
}

impl ErrorCode {
    /// The text a spreadsheet shows for the error.
    #[must_use]
    pub fn text(self) -> &'static str {
        match self {
            Self::Div0 => "#DIV/0!",
            Self::Value => "#VALUE!",
            Self::Ref => "#REF!",
            Self::Name => "#NAME?",
            Self::Num => "#NUM!",
            Self::Na => "#N/A",
            Self::Circular => "#CIRC!",
        }
    }
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.text())
    }
}

/// What a cell or a formula holds.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    /// A number.
    Number(f64),
    /// A text.
    Text(String),
    /// A boolean.
    Bool(bool),
    /// An empty cell.
    Empty,
    /// An error.
    Error(ErrorCode),
}

impl Value {
    /// The value as a number, the way a spreadsheet coerces it: a boolean is 1 or 0, an empty cell 0, a text that reads
    /// as a number is that number.
    pub(crate) fn number(&self) -> Result<f64, ErrorCode> {
        match self {
            Self::Number(number) => Ok(*number),
            Self::Bool(value) => Ok(f64::from(u8::from(*value))),
            Self::Empty => Ok(0.0),
            Self::Text(text) => parse_number(text).ok_or(ErrorCode::Value),
            Self::Error(code) => Err(*code),
        }
    }

    /// The value as a boolean.
    pub(crate) fn truth(&self) -> Result<bool, ErrorCode> {
        match self {
            Self::Bool(value) => Ok(*value),
            Self::Number(number) => Ok(*number != 0.0),
            Self::Empty => Ok(false),
            Self::Text(text) if text.eq_ignore_ascii_case("true") => Ok(true),
            Self::Text(text) if text.eq_ignore_ascii_case("false") => Ok(false),
            Self::Text(_) => Err(ErrorCode::Value),
            Self::Error(code) => Err(*code),
        }
    }

    /// The value as text.
    pub(crate) fn text(&self) -> Result<String, ErrorCode> {
        match self {
            Self::Text(text) => Ok(text.clone()),
            Self::Number(number) => Ok(format_number(*number)),
            Self::Bool(value) => Ok(if *value { "TRUE" } else { "FALSE" }.to_owned()),
            Self::Empty => Ok(String::new()),
            Self::Error(code) => Err(*code),
        }
    }

    /// The value as shown to a person or kept as the result of a formula.
    #[must_use]
    pub fn shown(&self) -> String {
        match self {
            Self::Number(number) => format_number(*number),
            Self::Text(text) => text.clone(),
            Self::Bool(value) => if *value { "TRUE" } else { "FALSE" }.to_owned(),
            Self::Empty => String::new(),
            Self::Error(code) => code.text().to_owned(),
        }
    }
}

/// A text as a number: spaces around it and a `%` after it are allowed (`"12"`, `" 3.5 "`, `"8%"`).
fn parse_number(text: &str) -> Option<f64> {
    let trimmed = text.trim();
    let (digits, percent) = trimmed
        .strip_suffix('%')
        .map_or((trimmed, false), |rest| (rest.trim_end(), true));
    if digits.is_empty() || !digits.chars().any(|c| c.is_ascii_digit()) {
        return None;
    }
    let number: f64 = digits.parse().ok()?;
    number
        .is_finite()
        .then_some(if percent { number / 100.0 } else { number })
}

/// A number as a spreadsheet shows it in a general cell: 15 significant digits, no noise (`0.1 + 0.2` is `0.3`).
#[must_use]
pub fn format_number(number: f64) -> String {
    if !number.is_finite() {
        return ErrorCode::Num.text().to_owned();
    }
    if number == 0.0 {
        return "0".to_owned();
    }
    // `{:.14e}` keeps 15 significant digits; reading it back drops the binary noise.
    let rounded: f64 = format!("{number:.14e}").parse().unwrap_or(number);
    format!("{rounded}")
}

#[cfg(test)]
mod tests {
    use super::{ErrorCode, Value, format_number};

    #[test]
    fn numbers_are_shown_without_noise() {
        assert_eq!(format_number(0.1 + 0.2), "0.3");
        assert_eq!(format_number(1_216_653.25), "1216653.25");
        assert_eq!(format_number(-0.0), "0");
        assert_eq!(format_number(1e21), "1000000000000000000000");
        assert_eq!(format_number(f64::NAN), "#NUM!");
    }

    #[test]
    fn values_coerce_like_a_spreadsheet() {
        assert_eq!(Value::Text(" 8% ".into()).number(), Ok(0.08));
        assert_eq!(Value::Text("abc".into()).number(), Err(ErrorCode::Value));
        assert_eq!(Value::Bool(true).number(), Ok(1.0));
        assert_eq!(Value::Empty.number(), Ok(0.0));
        assert_eq!(Value::Error(ErrorCode::Div0).number(), Err(ErrorCode::Div0));
        assert_eq!(Value::Number(2.0).shown(), "2");
    }
}
