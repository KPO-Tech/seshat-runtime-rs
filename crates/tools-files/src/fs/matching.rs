//! Finding the text an edit names: exactly, or with a tolerance a model's copy often needs (quotes, trailing spaces,
//! indentation), and, when nothing matches, the closest lines.

use std::fmt::Write as _;
use std::ops::Range;

/// What it took to find the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tolerance {
    /// Straight and curly quotes taken as one.
    Quotes,
    /// Whole lines, trailing spaces ignored.
    TrailingSpace,
    /// Whole lines, indentation ignored; `new` is shifted the same way.
    Indentation,
}

impl Tolerance {
    pub(crate) fn words(self) -> &'static str {
        match self {
            Self::Quotes => "with straight and curly quotes taken as one",
            Self::TrailingSpace => "ignoring spaces at the ends of lines",
            Self::Indentation => "ignoring indentation (the new text was shifted the same way)",
        }
    }
}

/// Where the text is, and what to put there.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Found {
    /// Byte ranges in the body, in order, not overlapping.
    pub(crate) ranges: Vec<Range<usize>>,
    /// The text to put in each range.
    pub(crate) replacement: String,
    /// `None` for an exact match.
    pub(crate) tolerance: Option<Tolerance>,
}

/// Finds `old` in `body` (both with LF line ends), trying the exact text first and each tolerance after.
pub(crate) fn find(body: &str, old: &str, new: &str) -> Option<Found> {
    let exact: Vec<Range<usize>> = body.match_indices(old).map(|(at, text)| at..at + text.len()).collect();
    if !exact.is_empty() {
        return Some(Found {
            ranges: exact,
            replacement: new.to_owned(),
            tolerance: None,
        });
    }
    if let Some(found) = by_quotes(body, old, new) {
        return Some(found);
    }
    by_lines(body, old, new, |line| line.trim_end(), Tolerance::TrailingSpace)
        .or_else(|| by_lines(body, old, new, str::trim, Tolerance::Indentation))
}

fn straight(c: char) -> char {
    match c {
        '\u{2018}' | '\u{2019}' => '\'',
        '\u{201C}' | '\u{201D}' => '"',
        other => other,
    }
}

/// `old` found with every quote made straight on both sides.
fn by_quotes(body: &str, old: &str, new: &str) -> Option<Found> {
    // The byte offset in `body` of each byte of the straightened body, and of its end.
    let mut flat = String::with_capacity(body.len());
    let mut origin = Vec::with_capacity(body.len() + 1);
    for (at, c) in body.char_indices() {
        let s = straight(c);
        for _ in 0..s.len_utf8() {
            origin.push(at);
        }
        flat.push(s);
    }
    origin.push(body.len());
    let wanted: String = old.chars().map(straight).collect();
    if flat == body && wanted == old {
        return None;
    }
    let ranges: Vec<Range<usize>> = flat
        .match_indices(&wanted)
        .map(|(at, text)| origin[at]..origin[at + text.len()])
        .collect();
    let first = ranges.first()?.clone();
    let matched = &body[first];
    Some(Found {
        replacement: quoted_like(new, matched),
        ranges,
        tolerance: Some(Tolerance::Quotes),
    })
}

/// `new` with the curly quotes `matched` uses, where it has straight ones.
fn quoted_like(new: &str, matched: &str) -> String {
    let curly_single = matched.contains(['\u{2018}', '\u{2019}']);
    let curly_double = matched.contains(['\u{201C}', '\u{201D}']);
    let mut out = String::with_capacity(new.len());
    let mut open_double = true;
    let mut previous: Option<char> = None;
    for c in new.chars() {
        let put = match c {
            '\'' if curly_single => {
                if previous.is_some_and(char::is_alphanumeric) {
                    '\u{2019}'
                } else {
                    '\u{2018}'
                }
            }
            '"' if curly_double => {
                open_double = !open_double;
                if open_double { '\u{201D}' } else { '\u{201C}' }
            }
            other => other,
        };
        out.push(put);
        previous = Some(c);
    }
    out
}

/// The lines of `body` with the byte offset where each starts.
fn lines_of(body: &str) -> Vec<(usize, &str)> {
    let mut lines = Vec::new();
    let mut at = 0;
    for line in body.split_inclusive('\n') {
        lines.push((at, line.strip_suffix('\n').unwrap_or(line)));
        at += line.len();
    }
    lines
}

/// `old` found as whole lines equal once `key` is applied to each.
fn by_lines(body: &str, old: &str, new: &str, key: fn(&str) -> &str, tolerance: Tolerance) -> Option<Found> {
    let ends_line = old.ends_with('\n');
    let wanted: Vec<&str> = old.strip_suffix('\n').unwrap_or(old).split('\n').collect();
    if wanted.iter().all(|line| key(line).is_empty()) {
        return None;
    }
    let lines = lines_of(body);
    let mut ranges = Vec::new();
    let mut first_match = None;
    let mut start = 0;
    while start + wanted.len() <= lines.len() {
        let window = &lines[start..start + wanted.len()];
        if window
            .iter()
            .zip(&wanted)
            .all(|((_, have), want)| key(have) == key(want))
        {
            let begin = window[0].0;
            let (last_at, last) = window[window.len() - 1];
            let mut end = last_at + last.len();
            if ends_line && body[end..].starts_with('\n') {
                end += 1;
            }
            first_match.get_or_insert(start);
            ranges.push(begin..end);
            start += wanted.len();
        } else {
            start += 1;
        }
    }
    let first = first_match?;
    let replacement = if tolerance == Tolerance::Indentation {
        shifted(
            new,
            indent_of(wanted_first(&wanted)),
            indent_of(first_nonblank(&lines[first..], wanted.len())),
        )
    } else {
        new.to_owned()
    };
    Some(Found {
        ranges,
        replacement,
        tolerance: Some(tolerance),
    })
}

fn wanted_first<'a>(wanted: &[&'a str]) -> &'a str {
    wanted
        .iter()
        .find(|line| !line.trim().is_empty())
        .copied()
        .unwrap_or("")
}

fn first_nonblank<'a>(window: &[(usize, &'a str)], len: usize) -> &'a str {
    window
        .iter()
        .take(len)
        .map(|(_, line)| *line)
        .find(|line| !line.trim().is_empty())
        .unwrap_or("")
}

fn indent_of(line: &str) -> &str {
    &line[..line.len() - line.trim_start().len()]
}

/// `new` with each line's leading `from` replaced by `to`; a line without it gets `to` in front.
fn shifted(new: &str, from: &str, to: &str) -> String {
    new.split_inclusive('\n')
        .map(|line| {
            if line.trim().is_empty() {
                line.to_owned()
            } else if let Some(rest) = line.strip_prefix(from) {
                format!("{to}{rest}")
            } else {
                format!("{to}{line}")
            }
        })
        .collect()
}

/// How alike two lines are, from 0 to 1: the share of the longer one their common start and end make.
fn alike(a: &str, b: &str) -> f64 {
    let (a, b) = (a.trim(), b.trim());
    let longest = a.chars().count().max(b.chars().count());
    if longest == 0 {
        return 1.0;
    }
    let prefix = a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count();
    let suffix = a
        .chars()
        .rev()
        .zip(b.chars().rev())
        .take_while(|(x, y)| x == y)
        .count()
        .min(longest - prefix);
    // Line lengths are far below 2^52: the conversions are exact.
    #[allow(clippy::cast_precision_loss)]
    let share = (prefix + suffix).min(longest) as f64 / longest as f64;
    share
}

/// The lines most like `old`, as a message for the model: where, how alike, and the first line that differs. `None`
/// when no lines are at least 60 % alike, or the search would be too long.
pub(crate) fn closest(body: &str, old: &str) -> Option<String> {
    let wanted: Vec<&str> = old.strip_suffix('\n').unwrap_or(old).split('\n').collect();
    let lines = lines_of(body);
    if wanted.len() > lines.len() || lines.len() * wanted.len() > 4_000_000 {
        return None;
    }
    let mut best = (0.0, 0);
    for start in 0..=lines.len() - wanted.len() {
        let total: f64 = lines[start..start + wanted.len()]
            .iter()
            .zip(&wanted)
            .map(|((_, have), want)| alike(have, want))
            .sum();
        // Fewer than 2^52 lines: exact.
        #[allow(clippy::cast_precision_loss)]
        let score = total / wanted.len() as f64;
        if score > best.0 {
            best = (score, start);
        }
    }
    let (score, start) = best;
    if score < 0.6 {
        return None;
    }
    let window = &lines[start..start + wanted.len()];
    let mut message = format!(
        "The closest text is at line{} {} ({:.0} % alike):",
        if wanted.len() == 1 { "" } else { "s" },
        if wanted.len() == 1 {
            (start + 1).to_string()
        } else {
            format!("{}-{}", start + 1, start + wanted.len())
        },
        score * 100.0
    );
    for (_, line) in window.iter().take(8) {
        let _ = write!(message, "\n{line}");
    }
    if let Some((offset, ((_, have), want))) = window
        .iter()
        .zip(&wanted)
        .enumerate()
        .find(|(_, ((_, have), want))| have != *want)
    {
        let _ = write!(
            message,
            "\nFirst difference, line {}: the file has `{}`, old_string has `{}`.",
            start + offset + 1,
            have.trim(),
            want.trim()
        );
    }
    Some(message)
}

#[cfg(test)]
mod tests {
    use super::{Tolerance, closest, find};

    fn apply(body: &str, old: &str, new: &str) -> Option<(String, Option<Tolerance>)> {
        let found = find(body, old, new)?;
        let mut out = body.to_owned();
        for range in found.ranges.iter().rev() {
            out.replace_range(range.clone(), &found.replacement);
        }
        Some((out, found.tolerance))
    }

    #[test]
    fn the_exact_text_comes_first() {
        assert_eq!(apply("a b a", "a", "x"), Some(("x b x".to_owned(), None)));
    }

    #[test]
    fn quotes_are_taken_as_one_and_the_file_style_is_kept() {
        let body = "say \u{201C}hi\u{201D} and it\u{2019}s done\n";
        let (out, tolerance) = apply(body, "\"hi\" and it's", "\"bye\" and it's").unwrap();
        assert_eq!(out, "say \u{201C}bye\u{201D} and it\u{2019}s done\n");
        assert_eq!(tolerance, Some(Tolerance::Quotes));
        // Straight in the file, curly in old_string: the new text is left as given.
        let (out, _) = apply("x = 'a'\n", "x = \u{2018}a\u{2019}", "x = 'b'").unwrap();
        assert_eq!(out, "x = 'b'\n");
    }

    #[test]
    fn trailing_spaces_are_ignored_on_whole_lines() {
        let body = "fn a() {   \n    one();\t\n}\n";
        let (out, tolerance) = apply(body, "fn a() {\n    one();\n}", "fn a() {\n    two();\n}").unwrap();
        assert_eq!(out, "fn a() {\n    two();\n}\n");
        assert_eq!(tolerance, Some(Tolerance::TrailingSpace));
    }

    #[test]
    fn indentation_is_ignored_and_the_new_text_shifted() {
        let body = "impl A {\n        fn a() {\n            one();\n        }\n}\n";
        let old = "fn a() {\n    one();\n}\n";
        let new = "fn a() {\n    two();\n    three();\n}\n";
        let (out, tolerance) = apply(body, old, new).unwrap();
        assert_eq!(
            out,
            "impl A {\n        fn a() {\n            two();\n            three();\n        }\n}\n"
        );
        assert_eq!(tolerance, Some(Tolerance::Indentation));
    }

    #[test]
    fn the_limits_of_tolerance() {
        // A different word is not a spacing difference.
        assert!(find("let total = 1;\n", "let sum = 1;", "x").is_none());
        // Spaces inside a line count.
        assert!(find("a  b\n", "a b", "x").is_none());
        // Blank lines only are never matched loosely.
        assert!(find("a\n\n\nb\n", "  \n", "x").is_none());
    }

    #[test]
    fn the_closest_lines_are_shown() {
        let body = "fn main() {\n    let total = compute(1, 2);\n    println!(\"{total}\");\n}\n";
        let message = closest(body, "    let totl = compute(1, 2);\n    println!(\"{total}\");").unwrap();
        assert!(message.starts_with("The closest text is at lines 2-3 ("), "{message}");
        assert!(
            message.contains("First difference, line 2: the file has `let total"),
            "{message}"
        );
        assert!(closest(body, "something else entirely").is_none());
    }
}
