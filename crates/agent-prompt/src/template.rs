//! The two things a text file can do beyond being text: lines gated by the tools in the list, and `{{name}}` values.
//!
//! A line that is only `<!-- if a b -->` opens a block kept when **all** the named tools are present, `<!-- if-any a b -->`
//! one kept when **at least one** is, and `<!-- end -->` closes the innermost block. Blocks nest. Any other line that is
//! only an HTML comment is a mistake and an error: a typo in a directive must not leak into a prompt.

use std::collections::{BTreeMap, BTreeSet};

use crate::error::{Error, Result};

/// Renders a text: keeps the lines the tools allow, fills the `{{name}}` values of what is kept, squeezes the blank lines
/// the removed blocks leave, and trims. `text_name` says which file it is, for the errors.
pub(crate) fn render(
    text_name: &'static str,
    text: &str,
    tools: &BTreeSet<String>,
    values: &BTreeMap<&str, String>,
) -> Result<String> {
    let kept = filter(text_name, text, tools)?;
    let filled = fill(text_name, &kept, values)?;
    Ok(squeeze(&filled))
}

/// The lines the tools allow.
fn filter(text_name: &'static str, text: &str, tools: &BTreeSet<String>) -> Result<String> {
    // One entry per open block: whether it lets its lines through (a closed block inside an open one stays closed).
    let mut open: Vec<bool> = Vec::new();
    let mut out = String::with_capacity(text.len());
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(inner) = trimmed.strip_prefix("<!--").and_then(|rest| rest.strip_suffix("-->")) {
            let words: Vec<&str> = inner.split_whitespace().collect();
            let bad = || Error::BadDirective {
                text: text_name,
                line: trimmed.to_owned(),
            };
            match words.as_slice() {
                ["end"] => {
                    open.pop().ok_or(Error::UnbalancedDirective { text: text_name })?;
                }
                ["if", names @ ..] if !names.is_empty() => {
                    let outer = open.iter().all(|&pass| pass);
                    open.push(outer && names.iter().all(|name| tools.contains(*name)));
                }
                ["if-any", names @ ..] if !names.is_empty() => {
                    let outer = open.iter().all(|&pass| pass);
                    open.push(outer && names.iter().any(|name| tools.contains(*name)));
                }
                _ => return Err(bad()),
            }
            continue;
        }
        if open.iter().all(|&pass| pass) {
            out.push_str(line);
            out.push('\n');
        }
    }
    if open.is_empty() {
        Ok(out)
    } else {
        Err(Error::UnbalancedDirective { text: text_name })
    }
}

/// Fills `{{name}}`. A name with no value is an error; a `{{` that is never closed is left as it is.
fn fill(text_name: &'static str, text: &str, values: &BTreeMap<&str, String>) -> Result<String> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("{{") {
        let Some(length) = rest[start + 2..].find("}}") else {
            break;
        };
        let name = rest[start + 2..start + 2 + length].trim();
        let value = values.get(name).ok_or_else(|| Error::MissingVariable {
            text: text_name,
            name: name.to_owned(),
        })?;
        out.push_str(&rest[..start]);
        out.push_str(value);
        rest = &rest[start + 2 + length + 2..];
    }
    out.push_str(rest);
    Ok(out)
}

/// At most one blank line in a row, no blank lines at the ends, no trailing spaces on a line.
fn squeeze(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut blank = false;
    for line in text.lines() {
        let line = line.trim_end();
        if line.is_empty() {
            blank = true;
            continue;
        }
        if blank && !out.is_empty() {
            out.push('\n');
        }
        blank = false;
        out.push_str(line);
        out.push('\n');
    }
    out.trim_end().to_owned()
}
