//! `tool_search`: the model finds a deferred tool, and the tool is loaded for its next step.
//!
//! The index is BM25 over the text of each tool: its name (counted twice, so the name weighs more than a passing word in a
//! description), its description, and the names and descriptions of its parameters. The catalogue is a few hundred tools at
//! most, so the index is built for each search: nothing to keep in step with a registry.

use std::collections::{BTreeSet, HashMap};
use std::fmt::Write as _;

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;
use seshat_core_types::ToolSpec;

use crate::{Deferred, ToolContext, ToolOutput, TypedTool};

/// How many tools a search returns when the call does not say.
pub const DEFAULT_RESULTS: usize = 8;
/// The most a search may return.
pub const MAX_RESULTS: usize = 20;

const K1: f64 = 1.2;
const B: f64 = 0.75;

const STOP_WORDS: &[&str] = &[
    "an", "and", "are", "as", "at", "be", "by", "do", "for", "from", "has", "have", "he", "in", "is", "it", "its",
    "of", "on", "or", "that", "the", "this", "to", "was", "were", "will", "with",
];

/// Arguments of `tool_search`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ToolSearchArgs {
    /// What to look for: keywords (a `+` in front of a word makes it required), or `select:name1,name2` for exact names.
    pub query: String,
    /// The most tools to return; default 8, at most 20.
    #[serde(default)]
    pub max_results: Option<usize>,
}

/// The `tool_search` tool over a [`Deferred`]. Register it with `register_typed`.
#[derive(Clone, Debug)]
pub struct ToolSearch {
    deferred: Deferred,
}

impl ToolSearch {
    /// The search over the tools `deferred` holds; what it finds is loaded in it.
    #[must_use]
    pub fn new(deferred: &Deferred) -> Self {
        Self {
            deferred: deferred.clone(),
        }
    }
}

impl TypedTool for ToolSearch {
    type Args = ToolSearchArgs;

    fn name(&self) -> &'static str {
        "tool_search"
    }

    fn description(&self) -> &'static str {
        include_str!("../prompts/tool_search.md")
    }

    /// Searching and loading change nothing of the user's.
    fn read_only(&self) -> bool {
        true
    }

    async fn run(&self, args: ToolSearchArgs, _ctx: &ToolContext) -> ToolOutput {
        let query = args.query.trim();
        if query.is_empty() {
            return ToolOutput::error("`query` is required: keywords, or `select:name1,name2`");
        }
        let catalog = self.deferred.catalog();
        if catalog.is_empty() {
            return ToolOutput::text("No deferred tools: every tool is already in your tool list.");
        }
        let (found, missing) = if let Some(names) = query.strip_prefix_ci("select:") {
            select(
                &catalog,
                names,
                args.max_results.unwrap_or(DEFAULT_RESULTS).clamp(1, MAX_RESULTS),
            )
        } else {
            // A family named in the query comes whole: its tools are made to be used together (a browser's snapshot
            // with its clicks), and the best eight of them may leave out the one that reads the page.
            let family = family(&catalog, query);
            let limit = args
                .max_results
                .unwrap_or_else(|| DEFAULT_RESULTS.max(family.len()))
                .clamp(1, MAX_RESULTS);
            let mut ranked = search(&catalog, query);
            // A stable sort: the family first, each part in the order of its score.
            ranked.sort_by_key(|at| !family.contains(at));
            ranked.truncate(limit);
            (ranked, Vec::new())
        };
        if found.is_empty() {
            let mut text = format!("No deferred tool matched `{query}` (searched {} tools).", catalog.len());
            if missing.is_empty() {
                text.push_str(" Try other or broader keywords.");
            } else {
                let _ = write!(text, " Not found: {}.", missing.join(", "));
            }
            return ToolOutput::text(text);
        }
        let names: Vec<&str> = found.iter().map(|&at| catalog[at].0.name.as_str()).collect();
        self.deferred.load(names.iter().copied());
        let mut text = format!(
            "{} tool(s) found for `{query}` (of {} deferred); they are loaded, so you can call them now:\n",
            found.len(),
            catalog.len()
        );
        for &at in &found {
            let _ = write!(
                text,
                "\n  {} - {}",
                catalog[at].0.name,
                first_sentence(&catalog[at].0.description, 80)
            );
        }
        if !missing.is_empty() {
            let _ = write!(text, "\n\nNot found: {}.", missing.join(", "));
        }
        ToolOutput::text(text)
    }
}

/// A prefix match that ignores the case, on a string.
trait StripPrefixCi {
    fn strip_prefix_ci(&self, prefix: &str) -> Option<&str>;
}

impl StripPrefixCi for str {
    fn strip_prefix_ci(&self, prefix: &str) -> Option<&str> {
        let head = self.get(..prefix.len())?;
        head.eq_ignore_ascii_case(prefix).then(|| &self[prefix.len()..])
    }
}

/// `select:`: the tools named, in the order named. Returns their positions and the names that match nothing.
fn select(catalog: &[(ToolSpec, bool)], names: &str, limit: usize) -> (Vec<usize>, Vec<String>) {
    let mut found = Vec::new();
    let mut missing = Vec::new();
    for name in names.split(',').map(str::trim).filter(|n| !n.is_empty()) {
        match catalog
            .iter()
            .position(|(spec, _)| spec.name.eq_ignore_ascii_case(name))
        {
            Some(at) if !found.contains(&at) => found.push(at),
            Some(_) => {}
            None => missing.push(name.to_owned()),
        }
    }
    found.truncate(limit);
    (found, missing)
}

/// The tools of the families a query names: a query word that starts at least two tool names, before a `_`
/// (`browser` for `browser_open`, `browser_click`...). Their positions, in the catalogue's order.
fn family(catalog: &[(ToolSpec, bool)], query: &str) -> Vec<usize> {
    let mut members = Vec::new();
    for word in query.split_whitespace() {
        let word = word.trim_start_matches('+').to_lowercase();
        if word.is_empty() {
            continue;
        }
        let prefix = format!("{word}_");
        let named: Vec<usize> = catalog
            .iter()
            .enumerate()
            .filter(|(_, (spec, _))| spec.name.to_lowercase().starts_with(&prefix))
            .map(|(at, _)| at)
            .collect();
        if named.len() >= 2 {
            members.extend(named.into_iter().filter(|at| !members.contains(at)).collect::<Vec<_>>());
        }
    }
    members
}

/// Words: BM25 ranking, with the `+words` required. Returns the positions of every match, best first.
fn search(catalog: &[(ToolSpec, bool)], query: &str) -> Vec<usize> {
    let mut required: Vec<String> = Vec::new();
    let mut words: Vec<String> = Vec::new();
    for word in query.split_whitespace() {
        let tokens = tokenize(word.trim_start_matches('+'));
        if word.starts_with('+') {
            required.extend(tokens.iter().cloned());
        }
        words.extend(tokens);
    }
    if words.is_empty() {
        return Vec::new();
    }
    let docs: Vec<Vec<String>> = catalog.iter().map(|(spec, _)| tokenize(&search_text(spec))).collect();
    let average = count(docs.iter().map(Vec::len).sum()) / count(docs.len());
    let mut frequency: HashMap<&str, usize> = HashMap::new();
    for doc in &docs {
        for token in doc.iter().collect::<BTreeSet<_>>() {
            *frequency.entry(token.as_str()).or_default() += 1;
        }
    }
    let n = count(docs.len());
    let mut scored: Vec<(usize, f64)> = Vec::new();
    for (at, doc) in docs.iter().enumerate() {
        if !required.iter().all(|word| doc.contains(word)) {
            continue;
        }
        let norm = 1.0 - B + B * count(doc.len()) / average.max(1.0);
        let mut score = 0.0;
        for word in &words {
            let df = count(frequency.get(word.as_str()).copied().unwrap_or(0));
            if df == 0.0 {
                continue;
            }
            let idf = ((n - df + 0.5) / (df + 0.5) + 1.0).ln();
            let tf = count(doc.iter().filter(|t| *t == word).count());
            score += idf * (tf * (K1 + 1.0)) / (tf + K1 * norm);
        }
        if score > 0.0 {
            scored.push((at, score));
        }
    }
    scored.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    scored.into_iter().map(|(at, _)| at).collect()
}

/// A count as a float: the counts here are tens at most, so nothing is lost.
fn count(n: usize) -> f64 {
    f64::from(u32::try_from(n).unwrap_or(u32::MAX))
}

/// The text a tool is found by: its name twice, its description, and its parameters.
fn search_text(spec: &ToolSpec) -> String {
    let mut text = format!("{0} {0} {1}", spec.name, spec.description);
    schema_text(&spec.input_schema, &mut text);
    text
}

/// The names and descriptions of the parameters of a schema, at any depth.
fn schema_text(schema: &Value, out: &mut String) {
    if let Some(description) = schema.get("description").and_then(Value::as_str) {
        let _ = write!(out, " {description}");
    }
    if let Some(properties) = schema.get("properties").and_then(Value::as_object) {
        for (name, property) in properties {
            let _ = write!(out, " {name}");
            schema_text(property, out);
        }
    }
    if let Some(items) = schema.get("items") {
        schema_text(items, out);
    }
}

/// Lower case words of letters and digits, at least two characters, without the stop words.
fn tokenize(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| word.chars().count() >= 2 && !STOP_WORDS.contains(word))
        .map(str::to_owned)
        .collect()
}

/// The first sentence of `text`, or its first `max` characters.
fn first_sentence(text: &str, max: usize) -> String {
    let text = text.trim();
    if let Some(end) = text.find(['.', '\n']).filter(|&end| end > 0 && end < max) {
        return text[..=end].trim_end().to_owned();
    }
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let cut: String = text.chars().take(max).collect();
    format!("{cut}...")
}
