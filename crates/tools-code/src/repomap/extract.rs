// Derived from wayland-core crates/wcore-repomap/src/extractor/{mod,rust,typescript}.rs (Apache-2.0, Copyright 2026
// Ferrox Labs), modified for Seshat.
//
// What a file defines, found line by line with one set of patterns per language (14.10h1): Rust and
// TypeScript/JavaScript from Wayland Core's patterns, Go and Python written here. Comments and strings are blanked
// first, so a name in them is not taken; the blanking keeps each character's place, so the line numbers hold and the
// signature is read from the line as written.

use std::collections::HashMap;
use std::path::Path;
use std::sync::OnceLock;

use regex::Regex;

/// The languages the map reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Language {
    Rust,
    Go,
    Python,
    TypeScript,
}

impl Language {
    /// The language of `path`, from its extension.
    pub(crate) fn of(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?.to_ascii_lowercase();
        Some(match extension.as_str() {
            "rs" => Self::Rust,
            "go" => Self::Go,
            "py" | "pyi" => Self::Python,
            "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs" => Self::TypeScript,
            _ => return None,
        })
    }
}

/// A definition in a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Symbol {
    /// `fn`, `struct`, `enum`, `trait`, `impl`, `mod`, `type`, `class`, `interface`, `const`, `macro`.
    pub(crate) kind: &'static str,
    /// Its name; an `impl` is named after what it implements.
    pub(crate) name: String,
    /// Its line, from 1.
    pub(crate) line: usize,
    /// The declaration's line as written, its trailing comment and `{` left out, at most [`SIGNATURE`] characters.
    pub(crate) signature: String,
    /// Whether other files can use it by its name (an `impl` or a `mod` cannot): what the ranking counts.
    pub(crate) named: bool,
    /// Whether it starts its line (not a method, not nested).
    pub(crate) top: bool,
    /// Whether it is in a Rust file's test module (after a `#[cfg(test)]` that starts its line).
    pub(crate) test: bool,
}

/// The most characters of a signature.
const SIGNATURE: usize = 160;

/// One pattern: its kind, whether it names something others use, and the pattern (its first group the name, or the
/// group `name`).
struct Rule {
    kind: &'static str,
    named: bool,
    pattern: Regex,
}

fn rule(kind: &'static str, named: bool, pattern: &str) -> Option<Rule> {
    // A literal pattern: the test `every_pattern_compiles` checks each, so none is ever left out at run time.
    Regex::new(pattern).ok().map(|pattern| Rule { kind, named, pattern })
}

const VIS: &str = r"(?:pub(?:\([^)]*\))?\s+)?";

fn rust_rules() -> Vec<Rule> {
    [
        // `impl Trait for Type` before the inherent `impl Type`, which would take it.
        rule(
            "impl",
            false,
            r"^\s*(?:unsafe\s+)?impl(?:\s*<[^>]*>)?\s+(?P<name>[A-Za-z_][A-Za-z0-9_:<>, '&]*?\s+for\s+[A-Za-z_][A-Za-z0-9_:<>, '&]*?)\s*(?:where\b|\{|$)",
        ),
        rule(
            "fn",
            true,
            &format!(r#"^\s*{VIS}(?:default\s+)?(?:async\s+|const\s+|unsafe\s+|extern\s+(?:"[^"]*"\s+)?)*fn\s+([A-Za-z_][A-Za-z0-9_]*)"#),
        ),
        rule("struct", true, &format!(r"^\s*{VIS}struct\s+([A-Za-z_][A-Za-z0-9_]*)")),
        rule("enum", true, &format!(r"^\s*{VIS}enum\s+([A-Za-z_][A-Za-z0-9_]*)")),
        rule("trait", true, &format!(r"^\s*{VIS}(?:unsafe\s+)?trait\s+([A-Za-z_][A-Za-z0-9_]*)")),
        rule("type", true, &format!(r"^\s*{VIS}type\s+([A-Za-z_][A-Za-z0-9_]*)")),
        rule("const", true, &format!(r"^\s*{VIS}(?:const|static)\s+(?:mut\s+)?([A-Z_][A-Z0-9_]*)\s*:")),
        rule("macro", true, r"^\s*macro_rules!\s*([A-Za-z_][A-Za-z0-9_]*)"),
        rule(
            "impl",
            false,
            r"^\s*(?:unsafe\s+)?impl(?:\s*<[^>]*>)?\s+(?P<name>[A-Za-z_][A-Za-z0-9_:<>, '&]*?)\s*(?:where\b|\{|$)",
        ),
        rule("mod", false, &format!(r"^\s*{VIS}mod\s+([A-Za-z_][A-Za-z0-9_]*)")),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn go_rules() -> Vec<Rule> {
    [
        // A method: `func (r *Type) Name(`, named after the method.
        rule("fn", true, r"^func\s*\([^)]*\)\s*(?P<name>[A-Za-z_][A-Za-z0-9_]*)"),
        rule("fn", true, r"^func\s+([A-Za-z_][A-Za-z0-9_]*)"),
        rule("type", true, r"^type\s+([A-Za-z_][A-Za-z0-9_]*)"),
        // Inside `type ( ... )`: an exported struct or interface.
        rule("type", true, r"^\s+([A-Z][A-Za-z0-9_]*)\s+(?:struct|interface)\s*\{"),
        rule("const", true, r"^(?:const|var)\s+([A-Z][A-Za-z0-9_]*)"),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn python_rules() -> Vec<Rule> {
    [
        rule("fn", true, r"^\s*(?:async\s+)?def\s+([A-Za-z_][A-Za-z0-9_]*)"),
        rule("class", true, r"^\s*class\s+([A-Za-z_][A-Za-z0-9_]*)"),
        rule("const", true, r"^([A-Z][A-Z0-9_]+)\s*(?::[^=]*)?="),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn typescript_rules() -> Vec<Rule> {
    const EXPORT: &str = r"(?:export\s+(?:default\s+)?)?(?:declare\s+)?";
    [
        rule(
            "fn",
            true,
            &format!(r"^\s*{EXPORT}(?:async\s+)?function\s*\*?\s*([A-Za-z_$][A-Za-z0-9_$]*)"),
        ),
        rule(
            "class",
            true,
            &format!(r"^\s*{EXPORT}(?:abstract\s+)?class\s+([A-Za-z_$][A-Za-z0-9_$]*)"),
        ),
        rule(
            "interface",
            true,
            &format!(r"^\s*{EXPORT}interface\s+([A-Za-z_$][A-Za-z0-9_$]*)"),
        ),
        rule(
            "type",
            true,
            &format!(r"^\s*{EXPORT}type\s+([A-Za-z_$][A-Za-z0-9_$]*)\s*(?:<|=)"),
        ),
        rule(
            "enum",
            true,
            &format!(r"^\s*{EXPORT}(?:const\s+)?enum\s+([A-Za-z_$][A-Za-z0-9_$]*)"),
        ),
        rule(
            "const",
            true,
            r"^\s*export\s+(?:const|let|var)\s+([A-Za-z_$][A-Za-z0-9_$]*)",
        ),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn rules(language: Language) -> &'static [Rule] {
    static RUST: OnceLock<Vec<Rule>> = OnceLock::new();
    static GO: OnceLock<Vec<Rule>> = OnceLock::new();
    static PYTHON: OnceLock<Vec<Rule>> = OnceLock::new();
    static TYPESCRIPT: OnceLock<Vec<Rule>> = OnceLock::new();
    match language {
        Language::Rust => RUST.get_or_init(rust_rules),
        Language::Go => GO.get_or_init(go_rules),
        Language::Python => PYTHON.get_or_init(python_rules),
        Language::TypeScript => TYPESCRIPT.get_or_init(typescript_rules),
    }
}

fn words() -> Option<&'static Regex> {
    static WORDS: OnceLock<Option<Regex>> = OnceLock::new();
    WORDS
        .get_or_init(|| Regex::new(r"[A-Za-z_][A-Za-z0-9_]{2,}").ok())
        .as_ref()
}

/// What `source` defines, and the words it uses (three characters or more, counted).
pub(crate) fn outline(language: Language, source: &str) -> (Vec<Symbol>, HashMap<String, u32>) {
    let blanked = blank(language, source);
    let rules = rules(language);
    let mut symbols = Vec::new();
    let mut tests = false;
    for (index, (line, written)) in blanked.lines().zip(source.lines()).enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        if language == Language::Rust && line.starts_with("#[cfg(test)]") {
            tests = true;
        }
        let Some((rule, name)) = rules.iter().find_map(|rule| {
            let captures = rule.pattern.captures(line)?;
            let name = captures.name("name").or_else(|| captures.get(1))?;
            Some((rule, name.as_str().split_whitespace().collect::<Vec<_>>().join(" ")))
        }) else {
            continue;
        };
        symbols.push(Symbol {
            kind: rule.kind,
            name,
            line: index + 1,
            signature: signature(written, line),
            named: rule.named,
            top: !line.starts_with(char::is_whitespace),
            test: tests,
        });
    }
    let mut mentions = HashMap::new();
    if let Some(words) = words() {
        for word in words.find_iter(&blanked) {
            *mentions.entry(word.as_str().to_owned()).or_insert(0) += 1;
        }
    }
    (symbols, mentions)
}

/// The declaration as written, up to its first `{` outside a string or where its blanked line ends (its body and
/// trailing comment left out), at most [`SIGNATURE`] characters.
fn signature(written: &str, blanked: &str) -> String {
    let kept = blanked
        .chars()
        .position(|c| c == '{')
        .unwrap_or_else(|| blanked.trim_end().chars().count());
    let text: String = written.chars().take(kept).collect();
    let text = text.trim().trim_end_matches('{').trim_end();
    if text.chars().count() > SIGNATURE {
        let cut: String = text.chars().take(SIGNATURE - 1).collect();
        format!("{cut}…")
    } else {
        text.to_owned()
    }
}

/// `source` with its comments and the insides of its strings turned into spaces, character for character, the line
/// ends kept.
pub(crate) fn blank(language: Language, source: &str) -> String {
    match language {
        Language::Python => blank_python(source),
        Language::Rust | Language::Go | Language::TypeScript => blank_c_like(language, source),
    }
}

/// Pushes a space for `c`, or the line end itself.
fn space(out: &mut String, c: char) {
    out.push(if c == '\n' { '\n' } else { ' ' });
}

/// `//` and `/* */` comments, `"..."` strings with escapes; in Rust `r#"..."#` raw strings and `'c'` characters (a
/// lifetime `'a` is left alone); in Go and TypeScript `` `...` `` strings (several lines) and `'...'` strings.
fn blank_c_like(language: Language, source: &str) -> String {
    let chars: Vec<char> = source.chars().collect();
    let mut out = String::with_capacity(source.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        if c == '/' && next == Some('/') {
            while i < chars.len() && chars[i] != '\n' {
                out.push(' ');
                i += 1;
            }
            continue;
        }
        if c == '/' && next == Some('*') {
            out.push_str("  ");
            i += 2;
            while i < chars.len() && !(chars[i] == '*' && chars.get(i + 1) == Some(&'/')) {
                space(&mut out, chars[i]);
                i += 1;
            }
            if i < chars.len() {
                out.push_str("  ");
                i += 2;
            }
            continue;
        }
        if language == Language::Rust && c == 'r' && matches!(next, Some('"' | '#')) {
            let hashes = chars[i + 1..].iter().take_while(|&&h| h == '#').count();
            if chars.get(i + 1 + hashes) == Some(&'"') {
                let open = 2 + hashes;
                out.extend(chars[i..i + open].iter());
                i += open;
                while i < chars.len() {
                    if chars[i] == '"' && chars[i + 1..].iter().take(hashes).filter(|&&h| h == '#').count() == hashes {
                        break;
                    }
                    space(&mut out, chars[i]);
                    i += 1;
                }
                let close = (1 + hashes).min(chars.len() - i);
                out.extend(chars[i..i + close].iter());
                i += close;
                continue;
            }
        }
        let quote = match c {
            '`' => language != Language::Rust,
            // In Rust a character `'x'` or `'\n'`; otherwise a lifetime or a label, left as it is.
            '\'' if language == Language::Rust => match next {
                Some('\\') => chars[i + 2..].iter().take(10).any(|&q| q == '\''),
                Some(_) => chars.get(i + 2) == Some(&'\''),
                None => false,
            },
            '"' | '\'' => true,
            _ => false,
        };
        if quote {
            out.push(c);
            i += 1;
            while i < chars.len() && chars[i] != c {
                if chars[i] == '\\' && i + 1 < chars.len() {
                    out.push(' ');
                    i += 1;
                }
                // Only a template literal spans lines; an unclosed string ends with its line.
                if chars[i] == '\n' && c != '`' && c != '"' {
                    break;
                }
                space(&mut out, chars[i]);
                i += 1;
            }
            if i < chars.len() && chars[i] == c {
                out.push(c);
                i += 1;
            }
            continue;
        }
        out.push(c);
        i += 1;
    }
    out
}

/// `#` comments and the insides of strings, `"""` and `'''` ones over several lines.
fn blank_python(source: &str) -> String {
    let chars: Vec<char> = source.chars().collect();
    let mut out = String::with_capacity(source.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '#' {
            while i < chars.len() && chars[i] != '\n' {
                out.push(' ');
                i += 1;
            }
            continue;
        }
        if c == '"' || c == '\'' {
            let triple = chars.get(i + 1) == Some(&c) && chars.get(i + 2) == Some(&c);
            let width = if triple { 3 } else { 1 };
            out.extend(std::iter::repeat_n(c, width));
            i += width;
            loop {
                if i >= chars.len() {
                    break;
                }
                if chars[i] == '\\' && i + 1 < chars.len() {
                    out.push(' ');
                    i += 1;
                    space(&mut out, chars[i]);
                    i += 1;
                    continue;
                }
                let closes =
                    chars[i] == c && (!triple || (chars.get(i + 1) == Some(&c) && chars.get(i + 2) == Some(&c)));
                if closes {
                    out.extend(std::iter::repeat_n(c, width));
                    i += width;
                    break;
                }
                if chars[i] == '\n' && !triple {
                    break;
                }
                space(&mut out, chars[i]);
                i += 1;
            }
            continue;
        }
        out.push(c);
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(language: Language, source: &str) -> Vec<(&'static str, String, usize)> {
        outline(language, source)
            .0
            .into_iter()
            .map(|symbol| (symbol.kind, symbol.name, symbol.line))
            .collect()
    }

    #[test]
    fn every_pattern_compiles() {
        assert_eq!(rust_rules().len(), 10);
        assert_eq!(go_rules().len(), 5);
        assert_eq!(python_rules().len(), 3);
        assert_eq!(typescript_rules().len(), 6);
        assert!(words().is_some());
    }

    #[test]
    fn rust_definitions_and_what_is_not_one() {
        let source = r#"//! fn in_a_doc() {}
use std::fmt;

/// A thing. fn in_a_doc_comment() {}
pub struct Thing<'a> { name: &'a str }
pub(crate) enum Kind { A }
pub trait Shape: Send {}
impl<'a> Thing<'a> {
    pub async fn new(name: &'a str) -> Self { // a trailing comment
        let glob = "src/**/*.rs fn in_a_string() {}";
        let c = '"';
        Self { name }
    }
}
impl fmt::Display for Thing<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { Ok(()) }
}
/* fn in_a_block() {} */
pub type Map = std::collections::HashMap<String, u32>;
pub const LIMIT: usize = 3;
macro_rules! say { () => {} }
mod tests;
const fn constant() -> u8 { 1 }
"#;
        assert_eq!(
            names(Language::Rust, source),
            [
                ("struct", "Thing".to_owned(), 5),
                ("enum", "Kind".to_owned(), 6),
                ("trait", "Shape".to_owned(), 7),
                ("impl", "Thing<'a>".to_owned(), 8),
                ("fn", "new".to_owned(), 9),
                ("impl", "fmt::Display for Thing<'_>".to_owned(), 15),
                ("fn", "fmt".to_owned(), 16),
                ("type", "Map".to_owned(), 19),
                ("const", "LIMIT".to_owned(), 20),
                ("macro", "say".to_owned(), 21),
                ("mod", "tests".to_owned(), 22),
                ("fn", "constant".to_owned(), 23),
            ]
        );
        let (symbols, mentions) = outline(Language::Rust, source);
        assert_eq!(
            symbols[4].signature, "pub async fn new(name: &'a str) -> Self",
            "the comment and the brace left out"
        );
        assert!(!mentions.contains_key("in_a_string") && !mentions.contains_key("in_a_doc_comment"));
        assert!(mentions.contains_key("Formatter"));
    }

    #[test]
    fn a_test_module_and_nesting_are_marked() {
        let source = "pub struct Top;
impl Top {
    pub fn method() {}
}
#[cfg(test)]
mod tests {
    fn helper() {}
}
";
        let (symbols, _) = outline(Language::Rust, source);
        let flags: Vec<(&str, bool, bool)> = symbols.iter().map(|s| (s.name.as_str(), s.top, s.test)).collect();
        assert_eq!(
            flags,
            [
                ("Top", true, false),
                ("Top", true, false),
                ("method", false, false),
                ("tests", true, true),
                ("helper", false, true)
            ]
        );
    }

    #[test]
    fn a_raw_string_hides_what_it_holds() {
        let source = "let s = r#\"\nfn hidden() {}\n\"#;\nfn shown() {}\n";
        assert_eq!(names(Language::Rust, source), [("fn", "shown".to_owned(), 4)]);
    }

    #[test]
    fn go_definitions() {
        let source = "package main\n\n// func Commented() {}\ntype Server struct {\n\tname string\n}\n\ntype (\n\tReader interface {\n\t\tRead() error\n\t}\n)\n\nfunc (s *Server) Start(port int) error {\n\treturn nil\n}\n\nfunc main() {\n\tprintln(\"func inString() {}\")\n}\n\nconst Version = \"1\"\n";
        assert_eq!(
            names(Language::Go, source),
            [
                ("type", "Server".to_owned(), 4),
                ("type", "Reader".to_owned(), 9),
                ("fn", "Start".to_owned(), 14),
                ("fn", "main".to_owned(), 18),
                ("const", "Version".to_owned(), 22),
            ]
        );
    }

    #[test]
    fn python_definitions() {
        let source = "MAX_SIZE = 10\n\nclass Store:\n    \"\"\"\n    def not_a_method(self): ...\n    \"\"\"\n    def get(self, key: str) -> int:  # def in_a_comment\n        return 1\n\nasync def fetch(url):\n    pass\n";
        assert_eq!(
            names(Language::Python, source),
            [
                ("const", "MAX_SIZE".to_owned(), 1),
                ("class", "Store".to_owned(), 3),
                ("fn", "get".to_owned(), 7),
                ("fn", "fetch".to_owned(), 10),
            ]
        );
        let (symbols, _) = outline(Language::Python, source);
        assert_eq!(symbols[2].signature, "def get(self, key: str) -> int:");
    }

    #[test]
    fn typescript_definitions() {
        let source = "import { x } from './x';\n// export function commented() {}\nexport default async function main() {}\nexport abstract class Base<T> {}\nexport interface Props { a: string }\nexport type Id = string;\nexport const enum Color { Red }\nexport const handler = () => 1;\nconst text = `\nfunction inTemplate() {}\n`;\nfunction local() {}\n";
        assert_eq!(
            names(Language::TypeScript, source),
            [
                ("fn", "main".to_owned(), 3),
                ("class", "Base".to_owned(), 4),
                ("interface", "Props".to_owned(), 5),
                ("type", "Id".to_owned(), 6),
                ("enum", "Color".to_owned(), 7),
                ("const", "handler".to_owned(), 8),
                ("fn", "local".to_owned(), 12),
            ]
        );
    }

    #[test]
    fn a_long_signature_is_cut() {
        let long = format!("pub fn long({}) {{}}\n", "a: u8, ".repeat(40));
        let (symbols, _) = outline(Language::Rust, &long);
        assert_eq!(symbols[0].signature.chars().count(), SIGNATURE);
        assert!(symbols[0].signature.ends_with('…'));
    }

    #[test]
    fn the_language_comes_from_the_extension() {
        assert_eq!(Language::of(Path::new("a/b.RS")), Some(Language::Rust));
        assert_eq!(Language::of(Path::new("x.tsx")), Some(Language::TypeScript));
        assert_eq!(Language::of(Path::new("x.pyi")), Some(Language::Python));
        assert_eq!(Language::of(Path::new("README.md")), None);
    }
}
