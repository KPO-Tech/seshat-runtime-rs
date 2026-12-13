//! The formula language: a tokenizer and a precedence parser for what a spreadsheet writes after the `=`.
//!
//! Numbers, texts in double quotes, booleans, cell references (`B2`, `$B$2`, `Sheet2!B2`, `'My sheet'!B2`), ranges
//! (`B2:B7`), names, function calls with `,` or `;` between the arguments, the operators `+ - * / ^ &`, the
//! comparisons, the percent suffix and parentheses. As in Excel, `-2^2` is 4 and `^` goes left to right.

/// How deep an expression may nest: a limit against input made to overflow the stack.
const MAX_DEPTH: usize = 128;

/// A cell reference: the sheet (when written), 0-based row and column.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Reference {
    pub(crate) sheet: Option<String>,
    pub(crate) row: u32,
    pub(crate) column: u16,
}

/// A binary operator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Op {
    Add,
    Sub,
    Mul,
    Div,
    Pow,
    Concat,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

/// A parsed formula.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Expr {
    Number(f64),
    Text(String),
    Bool(bool),
    Cell(Reference),
    Range(Reference, Reference),
    Name(String),
    Negate(Box<Expr>),
    Percent(Box<Expr>),
    Binary(Op, Box<Expr>, Box<Expr>),
    Call(String, Vec<Expr>),
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Number(f64),
    Text(String),
    /// A word: a function, a name, a cell, a sheet before `!`.
    Word(String),
    /// A sheet name in single quotes.
    Quoted(String),
    Op(char),
    /// `<>`, `<=` or `>=`.
    Compare(Op),
    LeftParen,
    RightParen,
    Separator,
    Colon,
    Bang,
    Percent,
}

/// The formula `text` (with or without its leading `=`) as an expression.
///
/// # Errors
///
/// What is wrong with it, for the person who wrote it.
pub(crate) fn parse(text: &str) -> Result<Expr, String> {
    let text = text.trim();
    let text = text.strip_prefix('=').unwrap_or(text);
    let tokens = tokenize(text)?;
    if tokens.is_empty() {
        return Err("the formula is empty".to_owned());
    }
    let mut parser = Parser {
        tokens,
        position: 0,
        depth: 0,
    };
    let expr = parser.expression(1)?;
    if let Some(token) = parser.tokens.get(parser.position) {
        return Err(format!("unexpected {} after the end of the formula", describe(token)));
    }
    Ok(expr)
}

fn describe(token: &Token) -> String {
    match token {
        Token::Number(number) => format!("the number {number}"),
        Token::Text(text) => format!("the text \"{text}\""),
        Token::Word(word) => format!("`{word}`"),
        Token::Quoted(name) => format!("`'{name}'`"),
        Token::Op(c) => format!("`{c}`"),
        Token::Compare(_) => "a comparison".to_owned(),
        Token::LeftParen => "`(`".to_owned(),
        Token::RightParen => "`)`".to_owned(),
        Token::Separator => "a separator".to_owned(),
        Token::Colon => "`:`".to_owned(),
        Token::Bang => "`!`".to_owned(),
        Token::Percent => "`%`".to_owned(),
    }
}

/// The text between `quote` characters starting at `start` (a doubled quote is one quote in the text), and the index after
/// the closing quote.
fn quoted(chars: &[char], start: usize, quote: char, unclosed: &str) -> Result<(String, usize), String> {
    let mut text = String::new();
    let mut index = start + 1;
    loop {
        match chars.get(index) {
            None => return Err(unclosed.to_owned()),
            Some(c) if *c == quote && chars.get(index + 1) == Some(&quote) => {
                text.push(quote);
                index += 2;
            }
            Some(c) if *c == quote => return Ok((text, index + 1)),
            Some(other) => {
                text.push(*other);
                index += 1;
            }
        }
    }
}

fn tokenize(text: &str) -> Result<Vec<Token>, String> {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();
    let mut index = 0;
    while index < chars.len() {
        let c = chars[index];
        match c {
            c if c.is_whitespace() => index += 1,
            '0'..='9' | '.' => {
                let start = index;
                while index < chars.len() && (chars[index].is_ascii_digit() || chars[index] == '.') {
                    index += 1;
                }
                if index < chars.len() && matches!(chars[index], 'e' | 'E') {
                    let mut end = index + 1;
                    if end < chars.len() && matches!(chars[end], '+' | '-') {
                        end += 1;
                    }
                    if end < chars.len() && chars[end].is_ascii_digit() {
                        while end < chars.len() && chars[end].is_ascii_digit() {
                            end += 1;
                        }
                        index = end;
                    }
                }
                let literal: String = chars[start..index].iter().collect();
                let number = literal
                    .parse::<f64>()
                    .map_err(|_| format!("`{literal}` is not a number"))?;
                tokens.push(Token::Number(number));
            }
            '"' => {
                let (text, next) = quoted(&chars, index, '"', "a text in quotes is not closed")?;
                tokens.push(Token::Text(text));
                index = next;
            }
            '\'' => {
                let (name, next) = quoted(&chars, index, '\'', "a sheet name in single quotes is not closed")?;
                tokens.push(Token::Quoted(name));
                index = next;
            }
            c if c.is_alphabetic() || c == '_' || c == '$' => {
                let start = index;
                while index < chars.len() && (chars[index].is_alphanumeric() || matches!(chars[index], '_' | '.' | '$'))
                {
                    index += 1;
                }
                tokens.push(Token::Word(chars[start..index].iter().collect()));
            }
            '<' | '>' => {
                let next = chars.get(index + 1);
                let token = match (c, next) {
                    ('<', Some('>')) => Token::Compare(Op::Ne),
                    ('<', Some('=')) => Token::Compare(Op::Le),
                    ('>', Some('=')) => Token::Compare(Op::Ge),
                    _ => Token::Op(c),
                };
                index += if matches!(token, Token::Compare(_)) { 2 } else { 1 };
                tokens.push(token);
            }
            '+' | '-' | '*' | '/' | '^' | '&' | '=' => {
                tokens.push(Token::Op(c));
                index += 1;
            }
            '(' => {
                tokens.push(Token::LeftParen);
                index += 1;
            }
            ')' => {
                tokens.push(Token::RightParen);
                index += 1;
            }
            ',' | ';' => {
                tokens.push(Token::Separator);
                index += 1;
            }
            ':' => {
                tokens.push(Token::Colon);
                index += 1;
            }
            '!' => {
                tokens.push(Token::Bang);
                index += 1;
            }
            '%' => {
                tokens.push(Token::Percent);
                index += 1;
            }
            other => return Err(format!("the character `{other}` is not part of a formula")),
        }
    }
    Ok(tokens)
}

struct Parser {
    tokens: Vec<Token>,
    position: usize,
    depth: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.position)
    }

    fn next(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.position).cloned();
        self.position += 1;
        token
    }

    /// The operator at the cursor, its precedence (higher binds tighter).
    fn binary(&self) -> Option<(Op, u8)> {
        Some(match self.peek()? {
            Token::Op('=') => (Op::Eq, 1),
            Token::Op('<') => (Op::Lt, 1),
            Token::Op('>') => (Op::Gt, 1),
            Token::Compare(op) => (*op, 1),
            Token::Op('&') => (Op::Concat, 2),
            Token::Op('+') => (Op::Add, 3),
            Token::Op('-') => (Op::Sub, 3),
            Token::Op('*') => (Op::Mul, 4),
            Token::Op('/') => (Op::Div, 4),
            Token::Op('^') => (Op::Pow, 5),
            _ => return None,
        })
    }

    fn expression(&mut self, minimum: u8) -> Result<Expr, String> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err("the formula nests too deep".to_owned());
        }
        let mut left = self.unary()?;
        while let Some((op, precedence)) = self.binary() {
            if precedence < minimum {
                break;
            }
            self.position += 1;
            let right = self.expression(precedence + 1)?;
            left = Expr::Binary(op, Box::new(left), Box::new(right));
        }
        self.depth -= 1;
        Ok(left)
    }

    fn unary(&mut self) -> Result<Expr, String> {
        match self.peek() {
            Some(Token::Op('-')) => {
                self.position += 1;
                self.depth += 1;
                if self.depth > MAX_DEPTH {
                    return Err("the formula nests too deep".to_owned());
                }
                let inner = self.unary()?;
                self.depth -= 1;
                Ok(Expr::Negate(Box::new(inner)))
            }
            Some(Token::Op('+')) => {
                self.position += 1;
                self.unary()
            }
            _ => self.postfix(),
        }
    }

    fn postfix(&mut self) -> Result<Expr, String> {
        let mut expr = self.atom()?;
        while self.peek() == Some(&Token::Percent) {
            self.position += 1;
            expr = Expr::Percent(Box::new(expr));
        }
        Ok(expr)
    }

    fn atom(&mut self) -> Result<Expr, String> {
        match self.next() {
            None => Err("the formula ends where a value is expected".to_owned()),
            Some(Token::Number(number)) => Ok(Expr::Number(number)),
            Some(Token::Text(text)) => Ok(Expr::Text(text)),
            Some(Token::LeftParen) => {
                let inner = self.expression(1)?;
                match self.next() {
                    Some(Token::RightParen) => Ok(inner),
                    _ => Err("a `(` is not closed".to_owned()),
                }
            }
            Some(Token::Quoted(sheet)) => {
                if self.next() != Some(Token::Bang) {
                    return Err(format!("`'{sheet}'` must be followed by `!` and a cell"));
                }
                self.reference_after_sheet(Some(sheet))
            }
            Some(Token::Word(word)) => self.word(word),
            Some(other) => Err(format!("unexpected {} where a value is expected", describe(&other))),
        }
    }

    fn word(&mut self, word: String) -> Result<Expr, String> {
        match self.peek() {
            Some(Token::LeftParen) => {
                self.position += 1;
                let mut arguments = Vec::new();
                if self.peek() == Some(&Token::RightParen) {
                    self.position += 1;
                    return Ok(Expr::Call(word.to_ascii_uppercase(), arguments));
                }
                loop {
                    // An omitted argument (`PMT(a,b,c,,1)`) is an empty one.
                    if matches!(self.peek(), Some(Token::Separator | Token::RightParen)) {
                        arguments.push(Expr::Name(String::new()));
                    } else {
                        arguments.push(self.expression(1)?);
                    }
                    match self.next() {
                        Some(Token::Separator) => {}
                        Some(Token::RightParen) => break,
                        _ => return Err(format!("the arguments of `{word}` are not closed with `)`")),
                    }
                }
                Ok(Expr::Call(word.to_ascii_uppercase(), arguments))
            }
            Some(Token::Bang) => {
                self.position += 1;
                self.reference_after_sheet(Some(word))
            }
            _ => {
                if word.eq_ignore_ascii_case("true") {
                    return Ok(Expr::Bool(true));
                }
                if word.eq_ignore_ascii_case("false") {
                    return Ok(Expr::Bool(false));
                }
                match cell_of(&word) {
                    Some((row, column)) => {
                        let first = Reference {
                            sheet: None,
                            row,
                            column,
                        };
                        self.range_from(first)
                    }
                    None => Ok(Expr::Name(word)),
                }
            }
        }
    }

    fn reference_after_sheet(&mut self, sheet: Option<String>) -> Result<Expr, String> {
        let Some(Token::Word(word)) = self.next() else {
            return Err("a sheet name must be followed by a cell such as B2".to_owned());
        };
        let (row, column) = cell_of(&word).ok_or_else(|| format!("`{word}` is not a cell such as B2"))?;
        self.range_from(Reference { sheet, row, column })
    }

    /// `first`, or the range `first:last` when a `:` follows.
    fn range_from(&mut self, first: Reference) -> Result<Expr, String> {
        if self.peek() != Some(&Token::Colon) {
            return Ok(Expr::Cell(first));
        }
        self.position += 1;
        let Some(Token::Word(word)) = self.next() else {
            return Err("a `:` must be followed by a cell such as B7".to_owned());
        };
        let (row, column) = cell_of(&word).ok_or_else(|| format!("`{word}` is not a cell such as B7"))?;
        let last = Reference {
            sheet: first.sheet.clone(),
            row,
            column,
        };
        Ok(Expr::Range(first, last))
    }
}

/// The 0-based row and column of a cell written `B2` or `$B$2`; `None` when the word is not a cell.
fn cell_of(word: &str) -> Option<(u32, u16)> {
    let word = word.replace('$', "");
    let split = word.find(|c: char| c.is_ascii_digit())?;
    let (letters, digits) = word.split_at(split);
    if letters.is_empty() || letters.len() > 3 || !letters.chars().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    if !digits.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let row: u32 = digits.parse().ok()?;
    if row == 0 || row > 1_048_576 {
        return None;
    }
    let mut column = 0u32;
    for letter in letters.bytes() {
        column = column * 26 + u32::from(letter.to_ascii_uppercase() - b'A') + 1;
    }
    if column > 16_384 {
        return None;
    }
    Some((row - 1, u16::try_from(column - 1).ok()?))
}

#[cfg(test)]
mod tests {
    use super::{Expr, Op, cell_of, parse};

    fn number(text: &str) -> f64 {
        match parse(text).unwrap() {
            Expr::Number(number) => number,
            other => panic!("not a number: {other:?}"),
        }
    }

    #[test]
    fn cells_and_names_are_told_apart() {
        assert_eq!(cell_of("B2"), Some((1, 1)));
        assert_eq!(cell_of("$AB$10"), Some((9, 27)));
        assert_eq!(cell_of("SUM"), None);
        assert_eq!(cell_of("A0"), None);
        assert_eq!(cell_of("rate1x"), None);
        assert!((number("1.5e2") - 150.0).abs() < 1e-9);
        assert!(matches!(parse("=rate").unwrap(), Expr::Name(_)));
    }

    #[test]
    fn precedence_follows_the_spreadsheet() {
        // -2^2 is 4 and 2^3^2 is (2^3)^2 = 64.
        let Expr::Binary(Op::Pow, left, _) = parse("-2^2").unwrap() else {
            panic!("not a power");
        };
        assert!(matches!(*left, Expr::Negate(_)));
        let Expr::Binary(Op::Pow, left, _) = parse("2^3^2").unwrap() else {
            panic!("not a power");
        };
        assert!(matches!(*left, Expr::Binary(Op::Pow, _, _)));
        let Expr::Binary(Op::Add, _, right) = parse("1+2*3").unwrap() else {
            panic!("not a sum");
        };
        assert!(matches!(*right, Expr::Binary(Op::Mul, _, _)));
    }

    #[test]
    fn references_ranges_and_calls_are_read() {
        assert!(matches!(parse("=Sheet2!B2").unwrap(), Expr::Cell(r) if r.sheet.as_deref() == Some("Sheet2")));
        assert!(matches!(parse("='My sheet'!$B$2:C4").unwrap(), Expr::Range(a, b)
            if a.sheet.as_deref() == Some("My sheet") && b.sheet == a.sheet && b.row == 3));
        let Expr::Call(name, arguments) = parse("=sum(A1:A3; 2, )").unwrap() else {
            panic!("not a call");
        };
        assert_eq!((name.as_str(), arguments.len()), ("SUM", 3));
        assert!(matches!(parse("=8%*2").unwrap(), Expr::Binary(Op::Mul, left, _) if matches!(*left, Expr::Percent(_))));
    }

    #[test]
    fn mistakes_are_named() {
        assert!(parse("=").unwrap_err().contains("empty"));
        assert!(parse("=1+").unwrap_err().contains("ends"));
        assert!(parse("=(1+2").unwrap_err().contains("not closed"));
        assert!(parse("=SUM(1,2").unwrap_err().contains("not closed"));
        assert!(parse("=1 2").unwrap_err().contains("unexpected"));
        assert!(parse("=\"open").unwrap_err().contains("not closed"));
        assert!(parse("=1#2").unwrap_err().contains("not part of a formula"));
        assert!(
            parse(&format!("={}1{}", "(".repeat(300), ")".repeat(300)))
                .unwrap_err()
                .contains("too deep")
        );
    }
}
