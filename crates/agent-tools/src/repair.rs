//! Arguments a model wrote as almost-JSON, read when what it meant is plain: a value or a key it forgot to quote
//! (`{"url":https://example.test/a}`, `{url: "x"}`), a comma before a closing bracket, the arguments wrapped in a
//! Markdown code block. Anything else is left unread: single quotes (an apostrophe in a value would be read as a
//! quote), text cut short (the call may not be what the model meant), a bare value holding quotes or brackets.

use serde_json::{Map, Value};

/// The arguments `raw` stands for, when they are an object and the mistakes are only the plain ones above.
pub(crate) fn repair(raw: &str) -> Option<Map<String, Value>> {
    let text = strip_fence(raw.trim());
    if let Ok(Value::Object(object)) = serde_json::from_str(text) {
        return Some(object);
    }
    let fixed = rewrite(text)?;
    match serde_json::from_str(&fixed) {
        Ok(Value::Object(object)) => Some(object),
        _ => None,
    }
}

/// The text inside a Markdown code block (```` ```json ... ``` ````), or the text itself.
fn strip_fence(text: &str) -> &str {
    let Some(inner) = text.strip_prefix("```").and_then(|rest| rest.strip_suffix("```")) else {
        return text;
    };
    let inner = inner.trim_start_matches(|c: char| c.is_ascii_alphanumeric());
    inner.trim()
}

/// What the scanner expects next outside a string.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Expect {
    /// A key, or the end of an object.
    Key,
    /// A value (after `:` in an object, or in an array).
    Value,
    /// A comma or a closing bracket.
    After,
}

/// The text with bare keys and values quoted and dangling commas dropped; `None` when it is not one of the plain
/// mistakes.
fn rewrite(text: &str) -> Option<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len() + 16);
    // The open containers: `true` for an object.
    let mut stack: Vec<bool> = Vec::new();
    let mut expect = Expect::Value;
    let mut index = 0;
    while index < chars.len() {
        let c = chars[index];
        if c.is_whitespace() {
            out.push(c);
            index += 1;
            continue;
        }
        match c {
            '"' => {
                let end = string_end(&chars, index)?;
                out.extend(&chars[index..=end]);
                index = end + 1;
                expect = match (expect, stack.last()) {
                    (Expect::Key, Some(true)) => Expect::Value,
                    _ => Expect::After,
                };
                // A key's colon is copied as it comes.
                if expect == Expect::Value {
                    let colon = skip_space(&chars, index);
                    if chars.get(colon) != Some(&':') {
                        return None;
                    }
                    out.extend(&chars[index..=colon]);
                    index = colon + 1;
                }
            }
            '{' | '[' => {
                out.push(c);
                stack.push(c == '{');
                expect = if c == '{' { Expect::Key } else { Expect::Value };
                index += 1;
            }
            '}' | ']' => {
                if stack.pop() != Some(c == '}') {
                    return None;
                }
                out.push(c);
                expect = Expect::After;
                index += 1;
            }
            ',' => {
                // A comma before a closing bracket is dropped.
                let next = skip_space(&chars, index + 1);
                if !matches!(chars.get(next), Some('}' | ']')) {
                    out.push(',');
                    expect = if stack.last() == Some(&true) {
                        Expect::Key
                    } else {
                        Expect::Value
                    };
                }
                index += 1;
            }
            _ if expect == Expect::Key => {
                // A bare key: a name, then a colon.
                let end = chars[index..]
                    .iter()
                    .position(|c| !(c.is_ascii_alphanumeric() || *c == '_'))
                    .map_or(chars.len(), |at| index + at);
                let colon = skip_space(&chars, end);
                if end == index || chars.get(colon) != Some(&':') {
                    return None;
                }
                let key: String = chars[index..end].iter().collect();
                out.push_str(&serde_json::to_string(&key).ok()?);
                out.push(':');
                index = colon + 1;
                expect = Expect::Value;
            }
            _ if expect == Expect::Value => {
                // A bare value: up to the next comma or closing bracket; in an object, a comma that does not open the next quoted key is
                // part of the text (a model that forgets the quotes writes a sentence with commas).
                let end = bare_value_end(&chars, index, stack.last() == Some(&true));
                let token: String = chars[index..end].iter().collect::<String>().trim().to_owned();
                if token.contains(['"', '{', '[']) {
                    return None;
                }
                let plain = matches!(token.as_str(), "true" | "false" | "null") || token.parse::<f64>().is_ok();
                if plain {
                    out.push_str(&token);
                } else {
                    out.push_str(&serde_json::to_string(&token).ok()?);
                }
                index = end;
                expect = Expect::After;
            }
            _ => return None,
        }
    }
    // Text cut short is not guessed at.
    stack.is_empty().then_some(out)
}

/// Where the bare value that starts at `start` ends.
fn bare_value_end(chars: &[char], start: usize, in_object: bool) -> usize {
    let mut index = start;
    while index < chars.len() {
        match chars[index] {
            '}' | ']' => return index,
            ',' if !in_object || opens_a_key(chars, index + 1) => return index,
            _ => index += 1,
        }
    }
    chars.len()
}

/// Whether what follows `from` is `"key":` or a closing bracket, so that the comma before it ends a value.
fn opens_a_key(chars: &[char], from: usize) -> bool {
    let quote = skip_space(chars, from);
    // A dangling comma before a closing bracket ends a value too.
    if matches!(chars.get(quote), Some('}' | ']')) {
        return true;
    }
    if chars.get(quote) != Some(&'"') {
        return false;
    }
    let Some(end) = string_end(chars, quote) else {
        return false;
    };
    chars.get(skip_space(chars, end + 1)) == Some(&':')
}

/// The index of the quote that closes the string opened at `start`.
fn string_end(chars: &[char], start: usize) -> Option<usize> {
    let mut index = start + 1;
    while index < chars.len() {
        match chars[index] {
            '\\' => index += 2,
            '"' => return Some(index),
            _ => index += 1,
        }
    }
    None
}

/// The first index from `from` that is not whitespace.
fn skip_space(chars: &[char], from: usize) -> usize {
    chars[from.min(chars.len())..]
        .iter()
        .position(|c| !c.is_whitespace())
        .map_or(chars.len(), |at| from + at)
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::repair;

    fn read(raw: &str) -> Option<Value> {
        repair(raw).map(Value::Object)
    }

    #[test]
    fn plain_mistakes_are_read() {
        assert_eq!(
            read(r#"{"url":https://quotes.toscrape.com/login}"#),
            Some(json!({"url": "https://quotes.toscrape.com/login"})),
            "the call of the trial"
        );
        assert_eq!(
            read(r#"{"path": notes.txt, "limit": 20, "all": true}"#),
            Some(json!({"path": "notes.txt", "limit": 20, "all": true}))
        );
        assert_eq!(
            read(r#"{url: "x", page_id: p1}"#),
            Some(json!({"url": "x", "page_id": "p1"}))
        );
        assert_eq!(
            read(r#"{"a": [1, 2,], "b": {"c": 3,},}"#),
            Some(json!({"a": [1, 2], "b": {"c": 3}}))
        );
        assert_eq!(read("```json\n{\"a\": 1}\n```"), Some(json!({"a": 1})));
        // A sentence with commas as a bare value (a small model's call that was sent again ten times).
        assert_eq!(
            read(
                r#"{"path":a.md,"summary":A one-page summary of the risks, organized into security, regulatory and more.,"kind":markdown}"#
            ),
            Some(
                json!({"path": "a.md", "summary": "A one-page summary of the risks, organized into security, regulatory and more.", "kind": "markdown"})
            )
        );
        assert_eq!(
            read(r#"{"kind":markdown,"summary":risks of mobile money, by area}"#),
            Some(json!({"kind": "markdown", "summary": "risks of mobile money, by area"}))
        );
        assert_eq!(
            read(r#"{"o": {"c": x, y}, "d": 1}"#),
            Some(json!({"o": {"c": "x, y"}, "d": 1}))
        );
        assert_eq!(read(r#"{"tags": [red, blue]}"#), Some(json!({"tags": ["red", "blue"]})));
        assert_eq!(
            read(r#"{"text": "a, b: \"c\" }"}"#),
            Some(json!({"text": "a, b: \"c\" }"})),
            "strings untouched"
        );
    }

    #[test]
    fn what_could_be_misread_is_left() {
        for raw in [
            r"{'url': 'https://x.test'}",         // single quotes
            r#"{"url": "https://x.test""#,        // cut short
            r#"{"path": "a.txt", "text": "half"#, // cut inside a string
            r#"{"text": say "hi"}"#,              // a bare value with quotes
            r#"{"a" 1}"#,                         // no colon
            r#"["a", "b"]"#,                      // not an object
            "just words",
            "",
        ] {
            assert_eq!(read(raw), None, "{raw}");
        }
    }
}
