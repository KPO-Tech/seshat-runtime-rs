//! The header of a `SKILL.md`: the YAML subset skill headers use, read strictly.

/// One value of the header.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Value {
    Text(String),
    List(Vec<String>),
}

impl Value {
    /// The value as one text: a list joined with `, `.
    pub(crate) fn text(&self) -> String {
        match self {
            Self::Text(text) => text.clone(),
            Self::List(items) => items.join(", "),
        }
    }
}

/// The header text and the body of a file that starts with a `---` line; `None` when it does not.
pub(crate) fn split(content: &str) -> Option<(&str, &str)> {
    let content = content.strip_prefix('\u{feff}').unwrap_or(content);
    let rest = content.strip_prefix("---")?;
    let rest = rest.strip_prefix("\r\n").or_else(|| rest.strip_prefix('\n'))?;
    let mut offset = 0;
    for line in rest.split_inclusive('\n') {
        if line.trim_end() == "---" {
            return Some((&rest[..offset], &rest[offset + line.len()..]));
        }
        offset += line.len();
    }
    None
}

/// The keys of `header`, in order. An error names the line it cannot read.
pub(crate) fn parse(header: &str) -> Result<Vec<(String, Value)>, String> {
    let lines: Vec<&str> = header.lines().map(|line| line.trim_end_matches('\r')).collect();
    let mut entries = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        index += 1;
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        if line.starts_with([' ', '\t']) {
            return Err(format!("line {index}: an indented line with no key above it"));
        }
        let Some((key, rest)) = line.split_once(':') else {
            return Err(format!("line {index}: expected `key: value`"));
        };
        let (key, rest) = (key.trim().to_owned(), rest.trim());
        let start = index;
        // The indented lines under the key.
        let mut block = Vec::new();
        while index < lines.len() && (lines[index].starts_with([' ', '\t']) || lines[index].trim().is_empty()) {
            block.push(lines[index]);
            index += 1;
        }
        while block.last().is_some_and(|line| line.trim().is_empty()) {
            block.pop();
            index -= 1;
        }
        let value = if let Some(style) = rest.strip_prefix(['|', '>']).map(|_| rest.as_bytes()[0]) {
            Value::Text(block_text(&block, style == b'|'))
        } else if rest.is_empty() {
            list(&block, start)?
        } else if !block.is_empty() {
            return Err(format!("line {}: an indented line under a value", start + 1));
        } else if let Some(inner) = rest.strip_prefix('[') {
            let inner = inner
                .strip_suffix(']')
                .ok_or_else(|| format!("line {start}: a list that does not close"))?;
            Value::List(
                inner
                    .split(',')
                    .map(|item| scalar(item.trim()))
                    .filter(|item| !item.is_empty())
                    .collect(),
            )
        } else if rest.starts_with('{') {
            return Err(format!("line {start}: a mapping, which skill headers do not use"));
        } else {
            Value::Text(scalar(rest))
        };
        entries.push((key, value));
    }
    Ok(entries)
}

/// `- item` lines; nothing at all is an empty text.
fn list(block: &[&str], start: usize) -> Result<Value, String> {
    if block.is_empty() {
        return Ok(Value::Text(String::new()));
    }
    // A nested mapping (`metadata:` with `version: "6.8.0"` under it, as the Agent Skills format allows, itself holding
    // lists or mappings): kept as its lines, their indentation under the key kept, the way the other keys a skill does
    // not need are kept.
    let first = block
        .iter()
        .map(|line| line.trim())
        .find(|line| !line.is_empty())
        .unwrap_or("");
    if !first.starts_with('-') {
        let indent = block
            .iter()
            .filter(|line| !line.trim().is_empty())
            .map(|line| line.len() - line.trim_start().len())
            .min()
            .unwrap_or(0);
        let lines: Vec<&str> = block
            .iter()
            .filter(|line| !line.trim().is_empty())
            .map(|line| line.get(indent..).unwrap_or(line.trim_start()).trim_end())
            .collect();
        return Ok(Value::Text(lines.join("\n")));
    }
    let mut items = Vec::new();
    for (offset, line) in block.iter().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        match line.strip_prefix('-') {
            Some(item) => items.push(scalar(item.trim())),
            None => {
                return Err(format!("line {}: a mapping line inside a list", start + offset + 1));
            }
        }
    }
    Ok(Value::List(items))
}

/// A `|` block keeps its lines; a `>` block folds them into one, a blank line making a new paragraph.
fn block_text(block: &[&str], literal: bool) -> String {
    let indent = block
        .iter()
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.len() - line.trim_start().len())
        .min()
        .unwrap_or(0);
    let lines: Vec<&str> = block
        .iter()
        .map(|line| if line.trim().is_empty() { "" } else { &line[indent..] })
        .collect();
    if literal {
        return lines.join("\n");
    }
    let mut text = String::new();
    for line in lines {
        if line.is_empty() {
            text.push('\n');
        } else {
            if !text.is_empty() && !text.ends_with('\n') {
                text.push(' ');
            }
            text.push_str(line);
        }
    }
    text
}

/// A plain or quoted scalar, without a trailing comment.
fn scalar(text: &str) -> String {
    if let Some(inner) = text
        .strip_prefix('"')
        .and_then(|rest| rest.rfind('"').map(|end| &rest[..end]))
    {
        let mut out = String::new();
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c != '\\' {
                out.push(c);
                continue;
            }
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some(other) => out.push(other),
                None => {}
            }
        }
        return out;
    }
    if let Some(inner) = text
        .strip_prefix('\'')
        .and_then(|rest| rest.rfind('\'').map(|end| &rest[..end]))
    {
        return inner.replace("''", "'");
    }
    let text = text.find(" #").map_or(text, |at| &text[..at]);
    text.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::{Value, parse, split};

    fn text(value: &str) -> Value {
        Value::Text(value.to_owned())
    }

    #[test]
    fn the_header_is_cut_from_the_body() {
        assert_eq!(split("---\nname: a\n---\nBody\n"), Some(("name: a\n", "Body\n")));
        assert_eq!(
            split("\u{feff}---\r\nname: a\r\n---\r\nBody"),
            Some(("name: a\r\n", "Body"))
        );
        assert_eq!(split("no header"), None);
        assert_eq!(split("---\nname: a\n"), None, "a header that never ends");
    }

    #[test]
    fn the_subset_is_read() {
        let header = "name: pdf-tools\n\
                      description: \"Fills \\\"PDF\\\" forms\"  \n\
                      # a comment\n\
                      quoted: 'it''s'\n\
                      plain: some text # a comment\n\
                      inline: [Read, \"Bash(git:*)\"]\n\
                      block:\n  - one\n  - two\n\
                      folded: >\n  first line\n  second line\n\n  new paragraph\n\
                      literal: |\n  keep\n    this\n\
                      empty:\n";
        assert_eq!(
            parse(header).unwrap(),
            [
                ("name".to_owned(), text("pdf-tools")),
                ("description".to_owned(), text("Fills \"PDF\" forms")),
                ("quoted".to_owned(), text("it's")),
                ("plain".to_owned(), text("some text")),
                (
                    "inline".to_owned(),
                    Value::List(vec!["Read".into(), "Bash(git:*)".into()])
                ),
                ("block".to_owned(), Value::List(vec!["one".into(), "two".into()])),
                ("folded".to_owned(), text("first line second line\nnew paragraph")),
                ("literal".to_owned(), text("keep\n  this")),
                ("empty".to_owned(), text("")),
            ]
        );
    }

    #[test]
    fn a_nested_mapping_is_kept_as_its_lines_with_their_indentation() {
        let entries = parse("metadata:\n  version: \"6.8.0\"\n  sponsors:\n    - \"SPONSORS.md\"\nname: a\n").unwrap();
        assert_eq!(
            entries,
            [
                (
                    "metadata".to_owned(),
                    text("version: \"6.8.0\"\nsponsors:\n  - \"SPONSORS.md\"")
                ),
                ("name".to_owned(), text("a")),
            ]
        );
    }

    #[test]
    fn what_it_cannot_read_is_an_error() {
        assert!(
            parse("list:\n  - one\n  key: two\n")
                .unwrap_err()
                .contains("mapping line inside a list")
        );
        assert!(parse("meta: {a: 1}\n").unwrap_err().contains("mapping"));
        assert!(parse("  stray\n").unwrap_err().starts_with("line 1"));
        assert!(parse("name a\n").unwrap_err().contains("key: value"));
        assert!(parse("list: [a, b\n").unwrap_err().contains("does not close"));
        assert!(parse("name: a\n  more\n").unwrap_err().contains("under a value"));
    }
}
