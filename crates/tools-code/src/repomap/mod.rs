//! A repo map (feature `repomap`, 14.10h1): a ranked outline of a project, its files and in each the definitions that
//! matter, cut to a token budget, so the agent sees a project's shape without reading it.
//!
//! As Aider's: a file matters when other files use the names it defines. The files are walked as `glob` and `grep`
//! walk them, each read once and kept in [`RepoMaps`] until it changes; the definitions are found by patterns, one set
//! per language (Rust, Go, Python, TypeScript/JavaScript).kj

mod extract;

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use schemars::JsonSchema;
use serde::Deserialize;
use tokio_util::sync::CancellationToken;

use self::extract::{Language, Symbol, outline};
use seshat_agent_tools::{ToolContext, ToolOutput, TypedTool};
use seshat_tools_files::fs::FileStates;
use seshat_tools_files::paths::{blocking, resolve, shown, walk};

/// The most source files a map reads.
const MAX_FILES: usize = 20_000;
/// The largest file it reads.
const MAX_FILE_BYTES: u64 = 512 * 1024;
/// How long a build may take before the map is given as it is.
const MAX_BUILD: Duration = Duration::from_secs(10);
/// The most outlines the cache keeps.
const KEPT: usize = 50_000;
/// A name defined in more files than this says little about which one is used (`new`, `run`, `get`...).
const COMMON_NAME: usize = 5;
/// Names that are words of the languages more than definitions: a file defining a function `u32` or `string` is not
/// what every file using the type or the word means.
const PLAIN_WORDS: &[&str] = &[
    "u16",
    "u32",
    "u64",
    "u128",
    "usize",
    "i16",
    "i32",
    "i64",
    "i128",
    "isize",
    "f32",
    "f64",
    "str",
    "bool",
    "char",
    "String",
    "Self",
    "self",
    "Vec",
    "Option",
    "Result",
    "Box",
    "int",
    "float",
    "bytes",
    "string",
    "number",
    "any",
    "void",
    "object",
    "None",
    "True",
    "False",
    "null",
    "undefined",
    "len",
    "error",
    "Error",
];
/// The kinds shown even when no other file uses them, when they start their line.
const TYPE_KINDS: &[&str] = &["struct", "enum", "trait", "class", "interface", "type"];

/// How much a use of `name`, defined in `definers` files, tells (Aider's weights): a long name in `snake_case` or
/// `camelCase` ten times more, a name starting with `_` or defined in many files ten times less.
fn telling(name: &str, definers: usize) -> f64 {
    let mut weight = 1.0;
    let mixed = name.contains('_') || name.chars().skip(1).any(char::is_uppercase);
    if name.len() >= 8 && mixed {
        weight *= 10.0;
    }
    if name.starts_with('_') {
        weight *= 0.1;
    }
    if definers > COMMON_NAME {
        weight *= 0.1;
    }
    weight
}
/// `PageRank`'s damping and iterations.
const DAMPING: f64 = 0.85;
const ITERATIONS: usize = 30;
/// About this many characters a token.
const CHARS_PER_TOKEN: usize = 4;

/// The tool this module offers.
pub const REPOMAP_TOOLS: &[&str] = &["repo_map"];

/// What one file defines and the words it uses.
#[derive(Debug)]
struct FileOutline {
    symbols: Vec<Symbol>,
    mentions: HashMap<String, u32>,
}

/// A file kept by the cache, with what tells whether it changed.
#[derive(Debug)]
struct Cached {
    len: u64,
    modified: Option<SystemTime>,
    outline: Arc<FileOutline>,
}

#[derive(Debug, Default)]
struct Cache {
    files: HashMap<PathBuf, Cached>,
    /// How many files were read (not taken from the cache): for the tests.
    reads: u64,
}

/// The outlines of the files read so far, shared by every map built from it: a file not changed since (same size and
/// modification time) is not read again. Cheap to clone.
#[derive(Clone, Debug, Default)]
pub struct RepoMaps {
    cache: Arc<Mutex<Cache>>,
}

/// Where a map should look first: files (path fragments) and names.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Focus {
    /// Path fragments (`src/fs`, `main.rs`): the files whose path holds one rank first.
    pub files: Vec<String>,
    /// Names (`FileStates`): the files defining one rank first.
    pub symbols: Vec<String>,
}

/// A project's files with their outlines, ready to be ranked and rendered.
#[derive(Debug)]
pub struct RepoMap {
    /// The files with a known language, by path as shown (relative, with `/`), sorted.
    files: Vec<(String, Arc<FileOutline>)>,
    /// Whether the build stopped early (too many files, too long, cancelled).
    partial: Option<&'static str>,
}

impl RepoMaps {
    /// An empty cache.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Maps the source files under `root` (canonical), leaving out what `.gitignore` and `states` keep out, in at most
    /// 10 s (then the map is partial). Blocking: run it on a blocking thread.
    #[must_use]
    pub fn build(&self, root: &Path, states: &FileStates, cancel: &CancellationToken) -> RepoMap {
        self.build_within(root, states, cancel, MAX_BUILD)
    }

    /// [`build`](Self::build) in at most `limit`: a build nobody waits for (the map of a prompt, made in the
    /// background) can take longer than one a call waits for.
    #[must_use]
    pub fn build_within(
        &self,
        root: &Path,
        states: &FileStates,
        cancel: &CancellationToken,
        limit: Duration,
    ) -> RepoMap {
        let started = Instant::now();
        let mut files = Vec::new();
        let mut partial = None;
        let mut seen = std::collections::HashSet::new();
        for entry in walk(root, states.out_of_reach(root)).filter_map(Result::ok) {
            if cancel.is_cancelled() {
                partial = Some("it was cancelled");
                break;
            }
            if started.elapsed() > limit {
                partial = Some("it took too long");
                break;
            }
            if !entry.file_type().is_some_and(|kind| kind.is_file()) {
                continue;
            }
            let path = entry.into_path();
            let Some(language) = Language::of(&path) else {
                continue;
            };
            if files.len() >= MAX_FILES {
                partial = Some("the project has too many source files");
                break;
            }
            let Some(outline) = self.outline(&path, language) else {
                continue;
            };
            seen.insert(path.clone());
            files.push((shown(root, &path), outline));
        }
        let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        if cache.files.len() > KEPT {
            cache.files.retain(|path, _| seen.contains(path));
        }
        drop(cache);
        files.sort_by(|a, b| a.0.cmp(&b.0));
        RepoMap { files, partial }
    }

    /// The outline of `path`: the cache's while the file has not changed, else read now. `None` when it cannot be read
    /// or is too large.
    fn outline(&self, path: &Path, language: Language) -> Option<Arc<FileOutline>> {
        let meta = std::fs::metadata(path).ok()?;
        if meta.len() > MAX_FILE_BYTES {
            return None;
        }
        let modified = meta.modified().ok();
        {
            let cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(kept) = cache.files.get(path)
                && kept.len == meta.len()
                && kept.modified == modified
            {
                return Some(Arc::clone(&kept.outline));
            }
        }
        let bytes = std::fs::read(path).ok()?;
        let text = String::from_utf8_lossy(&bytes);
        let (symbols, mentions) = outline(language, &text);
        let outline = Arc::new(FileOutline { symbols, mentions });
        let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        cache.reads += 1;
        cache.files.insert(
            path.to_path_buf(),
            Cached {
                len: meta.len(),
                modified,
                outline: Arc::clone(&outline),
            },
        );
        Some(outline)
    }

    /// The `repo_map` tool, walking as `states` allows.
    #[must_use]
    pub fn tool(&self, states: FileStates) -> RepoMapTool {
        RepoMapTool {
            maps: self.clone(),
            states,
        }
    }

    #[cfg(test)]
    fn reads(&self) -> u64 {
        self.cache.lock().unwrap_or_else(PoisonError::into_inner).reads
    }
}

impl RepoMap {
    /// How many source files it holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.files.len()
    }

    /// Whether it holds no source file.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// Whether the build stopped before the end (too many files, too long, cancelled): its ranking is then the
    /// ranking of the part read.
    #[must_use]
    pub fn is_partial(&self) -> bool {
        self.partial.is_some()
    }

    /// The files' indices, best first: those `focus` names (its files, then the files defining its names), then by
    /// `PageRank` over the graph where a file points at the files defining the names it uses, its start raised for the
    /// focus too (so the files near it come next).
    fn ranked(&self, focus: &Focus) -> Vec<usize> {
        let count = self.files.len();
        if count == 0 {
            return Vec::new();
        }
        // 0: a focus file, 1: a file defining a focus name, 2: the others.
        let tier: Vec<u8> = self
            .files
            .iter()
            .map(|(path, outline)| {
                if focus.takes_path(path) {
                    0
                } else if focus.takes_names(outline) {
                    1
                } else {
                    2
                }
            })
            .collect();
        #[allow(clippy::cast_precision_loss)] // a count of files, far below 2^52
        let boost = count as f64;
        let mut start: Vec<f64> = tier
            .iter()
            .map(|tier| match tier {
                0 => 1.0 + boost,
                1 => 1.0 + boost / 2.0,
                _ => 1.0,
            })
            .collect();
        let total: f64 = start.iter().sum();
        for weight in &mut start {
            *weight /= total;
        }
        let rank = page_rank(&self.edges(), &start);
        let mut order: Vec<usize> = (0..count).collect();
        order.sort_by(|&a, &b| {
            tier[a]
                .cmp(&tier[b])
                .then_with(|| rank[b].total_cmp(&rank[a]))
                .then_with(|| self.files[a].0.cmp(&self.files[b].0))
        });
        order
    }

    /// From each file to the files defining the names it uses, weighted by the root of how often and by how telling
    /// the name is. A name a file defines itself is its own when it uses it: six files each defining and calling
    /// `new` do not use one another.
    fn edges(&self) -> Vec<HashMap<usize, f64>> {
        let mut definers: HashMap<&str, Vec<usize>> = HashMap::new();
        for (index, (_, outline)) in self.files.iter().enumerate() {
            for symbol in outline.symbols.iter().filter(|symbol| symbol.named && !symbol.test) {
                if PLAIN_WORDS.contains(&symbol.name.as_str()) {
                    continue;
                }
                let files = definers.entry(symbol.name.as_str()).or_default();
                if files.last() != Some(&index) {
                    files.push(index);
                }
            }
        }
        let mut edges: Vec<HashMap<usize, f64>> = vec![HashMap::new(); self.files.len()];
        for (from, (_, outline)) in self.files.iter().enumerate() {
            for (word, times) in &outline.mentions {
                let Some(files) = definers.get(word.as_str()) else {
                    continue;
                };
                if files.contains(&from) {
                    continue;
                }
                let weight = telling(word, files.len()) * f64::from(*times).sqrt();
                for &to in files {
                    *edges[from].entry(to).or_default() += weight;
                }
            }
        }
        edges
    }

    /// The map as text for the model: file by file, best first, each definition on its line (`L12 pub fn ...`),
    /// until about `tokens` tokens are spent.
    ///
    /// A file shows what other files use of it and its types (`struct`, `enum`, `trait`, `class`, `interface`,
    /// `type` starting their line), not its test module; a file `focus` names shows all it defines. A file with
    /// nothing to show is left out.
    #[must_use]
    pub fn render(&self, tokens: usize, focus: &Focus) -> String {
        let budget = tokens.saturating_mul(CHARS_PER_TOKEN);
        // In how many files each word is used, and each name defined (`fmt`, `from`, `new`, defined in many files, are
        // trait methods and constructors more than what a file offers).
        let mut used: HashMap<&str, usize> = HashMap::new();
        let mut defined: HashMap<&str, usize> = HashMap::new();
        for (_, outline) in &self.files {
            for word in outline.mentions.keys() {
                *used.entry(word.as_str()).or_default() += 1;
            }
            for symbol in outline.symbols.iter().filter(|symbol| symbol.named) {
                *defined.entry(symbol.name.as_str()).or_default() += 1;
            }
        }
        let shown_of = |(path, outline): &(String, Arc<FileOutline>)| -> Vec<usize> {
            let focused = focus.takes_path(path) || focus.takes_names(outline);
            outline
                .symbols
                .iter()
                .enumerate()
                .filter(|(_, symbol)| !symbol.test)
                .filter(|(_, symbol)| {
                    let own = usize::from(outline.mentions.contains_key(&symbol.name));
                    let elsewhere = used.get(symbol.name.as_str()).copied().unwrap_or(0) > own;
                    let rare = defined.get(symbol.name.as_str()).copied().unwrap_or(0) <= COMMON_NAME;
                    focused || (symbol.named && elsewhere && rare) || (symbol.top && TYPE_KINDS.contains(&symbol.kind))
                })
                .map(|(index, _)| index)
                .collect()
        };
        let with_symbols = self.files.iter().filter(|file| !shown_of(file).is_empty()).count();
        if with_symbols == 0 {
            return if self.files.is_empty() {
                "No source file of a known language (Rust, Go, Python, TypeScript, JavaScript) here.".to_owned()
            } else {
                format!(
                    "{} source files, none defining anything the map shows.",
                    self.files.len()
                )
            };
        }
        let mut text = format!(
            "{with_symbols} of {} source files define something; the files the others use most come first.\n",
            self.files.len()
        );
        if let Some(why) = self.partial {
            let _ = writeln!(text, "(The map is partial: {why}.)");
        }
        let mut shown_files = 0;
        for index in self.ranked(focus) {
            let file = &self.files[index];
            let symbols = shown_of(file);
            if symbols.is_empty() {
                continue;
            }
            let mut block = format!("\n{}\n", file.0);
            for symbol in symbols.into_iter().map(|index| &file.1.symbols[index]) {
                let _ = writeln!(block, "  L{} {}", symbol.line, symbol.signature);
            }
            if text.len() + block.len() > budget {
                if shown_files == 0 {
                    // The first file alone is over the budget: as many of its lines as fit.
                    for line in block.lines() {
                        if text.len() + line.len() + 1 > budget {
                            break;
                        }
                        let _ = writeln!(text, "{line}");
                    }
                    shown_files = 1;
                }
                break;
            }
            text.push_str(&block);
            shown_files += 1;
        }
        let left = with_symbols - shown_files;
        if left > 0 {
            let _ = write!(
                text,
                "\n… {left} more files not shown (ask for more `tokens`, or set `focus_files` or `focus_symbols`)."
            );
        }
        text.trim_end().to_owned()
    }
}

/// `PageRank` over `edges`, starting from and teleporting to `start` (which sums to 1); a file with no edge gives its
/// rank back through `start`.
fn page_rank(edges: &[HashMap<usize, f64>], start: &[f64]) -> Vec<f64> {
    let out: Vec<f64> = edges.iter().map(|to| to.values().sum()).collect();
    let mut rank = start.to_vec();
    for _ in 0..ITERATIONS {
        let dangling: f64 = rank
            .iter()
            .zip(&out)
            .filter(|(_, sum)| **sum == 0.0)
            .map(|(rank, _)| rank)
            .sum();
        let mut next: Vec<f64> = start
            .iter()
            .map(|weight| (1.0 - DAMPING) * weight + DAMPING * dangling * weight)
            .collect();
        for (from, to) in edges.iter().enumerate() {
            if out[from] == 0.0 {
                continue;
            }
            for (&target, weight) in to {
                next[target] += DAMPING * rank[from] * weight / out[from];
            }
        }
        rank = next;
    }
    rank
}

impl Focus {
    /// Whether `path` holds one of the focus files' fragments.
    fn takes_path(&self, path: &str) -> bool {
        self.files
            .iter()
            .any(|part| !part.trim().is_empty() && path.contains(part.trim()))
    }

    /// Whether `outline` defines one of the focus names.
    fn takes_names(&self, outline: &FileOutline) -> bool {
        outline
            .symbols
            .iter()
            .any(|symbol| self.symbols.iter().any(|name| name == &symbol.name))
    }
}

/// Arguments of `repo_map`.
#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct RepoMapArgs {
    /// About how many tokens the map may take (256 to 8000; 2000 when left out).
    pub tokens: Option<usize>,
    /// Path fragments whose files rank first (`src/fs`, `main.rs`).
    #[serde(default)]
    pub focus_files: Vec<String>,
    /// Names whose defining files rank first (`FileStates`).
    #[serde(default)]
    pub focus_symbols: Vec<String>,
}

/// The `repo_map` tool.
#[derive(Clone, Debug)]
pub struct RepoMapTool {
    maps: RepoMaps,
    states: FileStates,
}

impl TypedTool for RepoMapTool {
    type Args = RepoMapArgs;

    fn name(&self) -> &'static str {
        REPOMAP_TOOLS[0]
    }

    fn read_only(&self) -> bool {
        true
    }

    fn description(&self) -> &'static str {
        "A ranked outline of the project: its source files (Rust, Go, Python, TypeScript, JavaScript), the ones the \
         others use most first, each with its definitions and their lines (`L12 pub fn name(...)`). Use it to see a \
         project's shape or find where something is defined before reading files; `focus_files` and `focus_symbols` \
         put the files you care about first, `tokens` makes it longer."
    }

    async fn run(&self, args: RepoMapArgs, ctx: &ToolContext) -> ToolOutput {
        let tool = self.clone();
        let root = ctx.working_dir.clone();
        let cancel = ctx.cancel.clone();
        blocking(move || {
            let target = match resolve(&root, ".") {
                Ok(target) => target,
                Err(message) => return ToolOutput::error(message),
            };
            let map = tool.maps.build(&target.root, &tool.states, &cancel);
            if cancel.is_cancelled() {
                return ToolOutput::error("the map was cancelled");
            }
            let tokens = args.tokens.unwrap_or(2_000).clamp(256, 8_000);
            let focus = Focus {
                files: args.focus_files,
                symbols: args.focus_symbols,
            };
            ToolOutput::text(map.render(tokens, &focus))
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use seshat_agent_tools::ToolRegistry;

    fn write(root: &Path, path: &str, text: &str) {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn project() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(
            root,
            "src/store.rs",
            "pub struct Store;\nimpl Store {\n    pub fn open() -> Self { Store }\n}\n",
        );
        for name in ["a", "b", "c"] {
            write(
                root,
                &format!("src/{name}.rs"),
                &format!("use crate::store::Store;\npub fn {name}_one() {{ let _ = Store::open(); }}\n"),
            );
        }
        write(root, "src/lonely.rs", "pub fn lonely_function() {}\n");
        write(root, "README.md", "# not code\n");
        dir
    }

    fn canonical(dir: &tempfile::TempDir) -> PathBuf {
        std::fs::canonicalize(dir.path()).unwrap()
    }

    fn order(text: &str) -> Vec<&str> {
        text.lines().filter(|line| line.starts_with("src/")).collect()
    }

    #[test]
    fn a_file_the_others_use_comes_first_and_a_focus_goes_before_it() {
        let dir = project();
        let root = canonical(&dir);
        let map = RepoMaps::new().build(&root, &FileStates::default(), &CancellationToken::new());
        assert_eq!(map.len(), 5, "the README is no source file");
        let text = map.render(2_000, &Focus::default());
        assert_eq!(order(&text)[0], "src/store.rs", "{text}");
        assert!(text.contains("  L1 pub struct Store;"), "{text}");
        assert!(
            text.lines().any(|line| line == "  L3 pub fn open() -> Self"),
            "the body left out: {text}"
        );
        let focused = map.render(
            2_000,
            &Focus {
                files: vec!["lonely".to_owned()],
                symbols: Vec::new(),
            },
        );
        assert_eq!(order(&focused)[0], "src/lonely.rs", "{focused}");
        let by_name = map.render(
            2_000,
            &Focus {
                files: Vec::new(),
                symbols: vec!["c_one".to_owned()],
            },
        );
        assert_eq!(order(&by_name)[0], "src/c.rs", "{by_name}");
    }

    #[test]
    fn a_name_defined_everywhere_weighs_little() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        // `new` is defined in six files: the file using it gives them little weight; `special` ranks its definer first.
        for index in 0..6 {
            write(root, &format!("m{index}.rs"), "pub fn new() {}\n");
        }
        write(root, "special.rs", "pub fn special() {}\n");
        write(root, "user.rs", "fn main() { new(); new(); new(); special(); }\n");
        let map = RepoMaps::new().build(&canonical(&dir), &FileStates::default(), &CancellationToken::new());
        let text = map.render(2_000, &Focus::default());
        let first = text
            .lines()
            .find(|line| !line.starts_with(' ') && line.contains(".rs"))
            .unwrap();
        assert_eq!(first, "special.rs", "{text}");
    }

    #[test]
    fn the_budget_cuts_the_map_and_says_so() {
        let dir = tempfile::tempdir().unwrap();
        // A chain: each file defines a function the next one uses, so each has something to show.
        for index in 0..20 {
            let uses = if index > 0 {
                format!("    step_number_{}();\n", index - 1)
            } else {
                String::new()
            };
            write(
                dir.path(),
                &format!("f{index:02}.rs"),
                &format!("pub fn step_number_{index}() {{\n{uses}}}\n"),
            );
        }
        write(dir.path(), "last.rs", "fn main() { step_number_19(); }\n");
        let map = RepoMaps::new().build(&canonical(&dir), &FileStates::default(), &CancellationToken::new());
        let whole = map.render(8_000, &Focus::default());
        assert!(!whole.contains("not shown"), "{whole}");
        let text = map.render(40, &Focus::default());
        assert!(text.len() <= 40 * CHARS_PER_TOKEN + 120, "{} chars: {text}", text.len());
        assert!(text.contains("more files not shown"), "{text}");
    }

    #[test]
    fn a_file_shows_what_others_use_and_its_types_not_its_tests() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            "lib.rs",
            "pub struct Shape;
pub fn used_elsewhere() {}
fn private_helper() {}
#[cfg(test)]
mod tests {
    fn used_elsewhere_test() {}
}
",
        );
        write(dir.path(), "main.rs", "fn main() { used_elsewhere(); }\n");
        let map = RepoMaps::new().build(&canonical(&dir), &FileStates::default(), &CancellationToken::new());
        let text = map.render(2_000, &Focus::default());
        assert!(
            text.contains("pub struct Shape") && text.contains("pub fn used_elsewhere()"),
            "{text}"
        );
        assert!(
            !text.contains("private_helper") && !text.contains("mod tests"),
            "{text}"
        );
        assert!(!text.contains("main.rs"), "nothing of it is used: {text}");
        let focused = map.render(
            2_000,
            &Focus {
                files: vec!["lib.rs".to_owned()],
                symbols: Vec::new(),
            },
        );
        assert!(focused.contains("private_helper"), "a focus file shows all: {focused}");
    }

    #[test]
    fn ignored_and_out_of_reach_files_are_left_out() {
        let dir = project();
        let root = canonical(&dir);
        write(&root, ".gitignore", "target/\n");
        write(&root, "target/gen.rs", "pub fn generated() {}\n");
        write(&root, "secret/keys.rs", "pub fn private_key() {}\n");
        let states = FileStates::default().denying(vec![root.join("secret")]);
        let map = RepoMaps::new().build(&root, &states, &CancellationToken::new());
        let text = map.render(2_000, &Focus::default());
        assert!(!text.contains("generated") && !text.contains("private_key"), "{text}");
        assert_eq!(map.len(), 5);
    }

    #[test]
    fn an_unchanged_file_is_not_read_again() {
        let dir = project();
        let root = canonical(&dir);
        let maps = RepoMaps::new();
        let _ = maps.build(&root, &FileStates::default(), &CancellationToken::new());
        assert_eq!(maps.reads(), 5);
        let _ = maps.build(&root, &FileStates::default(), &CancellationToken::new());
        assert_eq!(maps.reads(), 5, "all from the cache");
        write(
            &root,
            "src/lonely.rs",
            "pub fn lonely_function() {}\npub fn another() {}\n",
        );
        let map = maps.build(&root, &FileStates::default(), &CancellationToken::new());
        assert_eq!(maps.reads(), 6, "the changed file only");
        let focus = Focus {
            files: vec!["lonely".to_owned()],
            symbols: Vec::new(),
        };
        assert!(map.render(2_000, &focus).contains("pub fn another()"));
    }

    #[test]
    fn a_build_out_of_time_is_partial_and_says_so() {
        let dir = project();
        let maps = RepoMaps::new();
        let map = maps.build_within(
            &canonical(&dir),
            &FileStates::default(),
            &CancellationToken::new(),
            Duration::ZERO,
        );
        assert!(map.is_partial());
        let whole = maps.build(&canonical(&dir), &FileStates::default(), &CancellationToken::new());
        assert!(!whole.is_partial());
        let cancelled = CancellationToken::new();
        cancelled.cancel();
        let stopped = maps.build(&canonical(&dir), &FileStates::default(), &cancelled);
        assert!(stopped.is_partial() && stopped.is_empty());
    }

    #[test]
    fn a_folder_without_source_says_so() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "notes.txt", "hello");
        let map = RepoMaps::new().build(&canonical(&dir), &FileStates::default(), &CancellationToken::new());
        assert!(map.is_empty());
        assert!(map.render(1_000, &Focus::default()).starts_with("No source file"));
    }

    #[tokio::test]
    async fn the_tool_answers_through_a_registry() {
        let dir = project();
        let mut tools = ToolRegistry::new();
        tools
            .register_typed(RepoMaps::new().tool(FileStates::default()))
            .unwrap();
        let ctx = ToolContext::new(dir.path(), CancellationToken::new());
        let answer = tools
            .call("repo_map", serde_json::json!({"focus_files": ["lonely"]}), &ctx)
            .await;
        assert!(!answer.is_error, "{}", answer.text_content());
        assert_eq!(order(&answer.text_content())[0], "src/lonely.rs");
        let spec = tools.get("repo_map").unwrap().spec().clone();
        assert!(spec.description.contains("focus_files"));
    }
}
